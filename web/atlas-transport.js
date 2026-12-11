/**
 * 宿主消息存在单包上限。此层只重组受限传输，完成后仍由业务 gate 校验项目和快照。
 * 传输 ID 不构成授权；重复冲突、过期或超量的片段必须整体拒绝。
 */
const MAX_TRANSPORT_BYTES = 96 * 1024 * 1024;
const CHUNK_BYTES = 256 * 1024;
// UTF-8 片边界最多回退 3 字节；精确 96 MiB 的正文可能需要第 385 个尾片。
const MAX_CHUNKS = Math.ceil(MAX_TRANSPORT_BYTES / (CHUNK_BYTES - 3));

export function encodeTransport(envelope, projectId, transferId) {
  const raw = JSON.stringify(envelope), encoder = new TextEncoder(), bytes = encoder.encode(raw);
  if (bytes.byteLength <= 1024 * 1024) return [raw];
  if (bytes.byteLength > MAX_TRANSPORT_BYTES) throw new Error("请求超过 96 MiB 传输上限，请分批保存或导入。");
  if (!projectId || !transferId) throw new Error("大型请求缺少项目或传输标识。");
  const decoder = new TextDecoder("utf-8", { fatal: true }), chunks = [];
  for (let start = 0; start < bytes.byteLength;) {
    let end = Math.min(start + CHUNK_BYTES, bytes.byteLength);
    // 仅在 UTF-8 码点边界切片，避免中文或 emoji 在消息中变成替换字符。
    while (end < bytes.byteLength && (bytes[end] & 0xc0) === 0x80) end--;
    chunks.push(decoder.decode(bytes.subarray(start, end)));
    start = end;
  }
  if (chunks.length > MAX_CHUNKS) throw new Error("请求分片超过 385 个，请分批保存或导入。");
  return chunks.map((chunk, index) => JSON.stringify({ requestId: envelope.requestId, type: "transport-chunk",
    payload: { projectId, transferId, index, total: chunks.length, chunk } }));
}

export class ChunkAssembler {
  constructor({ now = () => Date.now(), ttl = 30000, maxBytes = MAX_TRANSPORT_BYTES } = {}) {
    this.now = now;
    this.ttl = ttl;
    this.maxBytes = maxBytes;
    this.transfers = new Map();
    this.bytes = 0;
    this.encoder = new TextEncoder();
  }
  clear() { this.transfers.clear(); this.bytes = 0; }
  remove(id) {
    const transfer = this.transfers.get(id);
    if (transfer) this.bytes -= transfer.bytes;
    this.transfers.delete(id);
  }
  expire() {
    const expired = [];
    for (const [id, transfer] of this.transfers) {
      if (this.now() - transfer.createdAt >= this.ttl) { expired.push(id); this.remove(id); }
    }
    return expired;
  }
  push(message) {
    this.expire();
    const data = message?.data || {};
    const { transferId, projectId, index, total, chunk } = data;
    if (typeof transferId !== "string" || !transferId || transferId.length > 256 ||
      typeof projectId !== "string" || !projectId || projectId.length > 512 ||
      !Number.isInteger(index) || !Number.isInteger(total) || total < 1 || total > MAX_CHUNKS ||
      index < 0 || index >= total || typeof chunk !== "string") {
      throw new Error("宿主分片格式无效，未应用消息。");
    }
    const size = this.encoder.encode(chunk).byteLength;
    if (size > CHUNK_BYTES) { this.remove(transferId); throw new Error("宿主单个分片超过 256 KiB。"); }
    let transfer = this.transfers.get(transferId);
    if (!transfer) {
      if (this.transfers.size >= 4) throw new Error("同时接收的大型消息过多，请重试。");
      transfer = { projectId, requestId: message.requestId, total, parts: new Map(), bytes: 0, createdAt: this.now() };
      this.transfers.set(transferId, transfer);
    }
    if (transfer.projectId !== projectId || transfer.requestId !== message.requestId || transfer.total !== total) {
      this.remove(transferId); throw new Error("宿主分片归属冲突，已丢弃整条消息。");
    }
    if (transfer.parts.has(index)) {
      if (transfer.parts.get(index) !== chunk) { this.remove(transferId); throw new Error("宿主重复分片内容冲突，已丢弃消息。"); }
      return null;
    }
    if (transfer.bytes + size > this.maxBytes || this.bytes + size > this.maxBytes) {
      this.remove(transferId); throw new Error("宿主消息累计超过 96 MiB，未应用消息。");
    }
    transfer.parts.set(index, chunk); transfer.bytes += size; this.bytes += size;
    if (transfer.parts.size !== total) return null;
    const parts = [];
    for (let n = 0; n < total; n++) parts.push(transfer.parts.get(n));
    this.remove(transferId);
    const raw = parts.join("");
    let envelope;
    try { envelope = JSON.parse(raw); } catch { throw new Error("宿主分片重组后不是有效 JSON。"); }
    if (!envelope || typeof envelope !== "object" || envelope.type === "transport-chunk" ||
      envelope.requestId !== message.requestId) throw new Error("宿主重组消息的请求归属无效。");
    return envelope;
  }
}
