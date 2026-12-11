import { describe, expect, test } from "bun:test";
import { ChunkAssembler, encodeTransport } from "../web/atlas-transport.js";

const encoder = new TextEncoder();
const MIB = 1024 * 1024;
function incoming(encoded) {
  const { payload, ...message } = JSON.parse(encoded);
  return { ...message, data: payload };
}
function fragment(id, index, total, chunk) {
  return { type: "transport-chunk", requestId: "request", data: {
    projectId: "project", transferId: id, index, total, chunk
  } };
}

describe("expanded analysis graph transport budget", () => {
  test("32MiB UTF8 envelope uses bounded tail fragment and roundtrips; one extra byte is rejected", () => {
    const envelope = { type: "state", requestId: "request", data: { text: "" } };
    const overhead = encoder.encode(JSON.stringify(envelope)).byteLength;
    const payloadBytes = 32 * MIB - overhead;
    envelope.data.text = "界".repeat(Math.floor(payloadBytes / 3)) + "x".repeat(payloadBytes % 3);
    expect(encoder.encode(JSON.stringify(envelope)).byteLength).toBe(32 * MIB);
    const frames = encodeTransport(envelope, "project", "boundary");
    expect(frames).toHaveLength(129);
    const assembler = new ChunkAssembler();
    let received = null;
    for (const frame of frames) {
      const message = incoming(frame);
      expect(encoder.encode(message.data.chunk).byteLength).toBeLessThanOrEqual(256 * 1024);
      expect(message.data.chunk).not.toContain("\ufffd");
      received = assembler.push(message);
    }
    expect(received).toEqual(envelope);
    expect(assembler.bytes).toBe(0);
    expect(assembler.transfers.size).toBe(0);
    envelope.data.text += "x";
    expect(() => encodeTransport(envelope, "project", "overflow")).toThrow("32 MiB");
  });

  test("byte and fragment limits stay independent and partial transfers are released on overflow", () => {
    expect(() => new ChunkAssembler().push(fragment("count", 0, 130, "x"))).toThrow("格式无效");
    expect(() => new ChunkAssembler().push(fragment("single", 0, 2, "x".repeat(256 * 1024 + 1))))
      .toThrow("256 KiB");
    const shared = new ChunkAssembler({ maxBytes: 10 });
    shared.push(fragment("first", 0, 2, "123456"));
    expect(() => shared.push(fragment("second", 0, 2, "12345"))).toThrow("32 MiB");
    expect(shared.transfers.size).toBe(1);
    expect(shared.bytes).toBe(6);
    shared.clear();
    expect(shared.bytes).toBe(0);
  });
});
