// Session-only view checkpoints. No browser storage, project writes, secrets or note bodies.
export const RUNTIME_VIEW_LIMIT = 512 * 1024;

export function matchingRuntimeView(state) {
  const value = state?.runtimeView;
  if (!value || value.projectId !== state.projectId || value.projectRoot !== state.projectRoot ||
      value.expectedSnapshotId !== (state.graph?.snapshotId || "") || !value.view ||
      typeof value.viewDirty !== "boolean") return null;
  return value;
}

export function createRuntimeView({ clientId, read, send, setTimer = setTimeout, clearTimer = clearTimeout, delay = 250 }) {
  let enabled = false, sequence = 0, timer = null, lastAcknowledged = "", acknowledgedSequence = 0;
  const pending = new Map();
  const cancelTimer = () => { if (timer !== null) clearTimer(timer); timer = null; };
  const capture = () => {
    if (!enabled) return null;
    const value = read();
    if (!value?.projectId || !value.projectRoot) return null;
    const fingerprint = JSON.stringify(value);
    if (new TextEncoder().encode(fingerprint).byteLength > RUNTIME_VIEW_LIMIT - 256)
      throw new Error("临时视图超过 512 KiB，未切换窗口。");
    return { value, fingerprint };
  };
  const background = () => { flush().catch(() => {}); };
  function schedule() {
    if (!enabled) return;
    cancelTimer();
    timer = setTimer(() => { timer = null; background(); }, delay);
  }
  function flush(force = false) {
    cancelTimer();
    let captured;
    try { captured = capture(); } catch (error) { return Promise.reject(error); }
    if (!captured) return Promise.resolve();
    if (!force && captured.fingerprint === lastAcknowledged) return Promise.resolve();
    for (const item of pending.values()) {
      if (item.fingerprint === captured.fingerprint) return item.promise;
    }
    // Background updates never queue a stream of WASM calls while a previous
    // checkpoint is outstanding. A pre-move caller waits, then captures again.
    if (pending.size) {
      const previous = [...pending.values()].at(-1).promise;
      return previous.then(() => flush(force));
    }
    const payload = { ...captured.value, runtimeClientId: clientId, viewSequence: ++sequence };
    let resolve, reject;
    const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
    pending.set(sequence, { fingerprint: captured.fingerprint, promise, resolve, reject, payload });
    let request;
    try { request = send(payload); } catch (error) { settle(payload, { message: String(error) }); }
    if (!request && pending.has(payload.viewSequence)) settle(payload, { message: "无法发送临时视图，请保持当前窗口重试。" });
    return promise;
  }
  function settle(payload, error) {
    if (payload?.runtimeClientId !== clientId) return;
    const item = pending.get(payload.viewSequence);
    if (!item) return;
    pending.delete(payload.viewSequence);
    if (error) item.reject(new Error(error.message || "宿主未确认临时视图，未切换窗口。"));
    else {
      if (payload.viewSequence >= acknowledgedSequence) {
        acknowledgedSequence = payload.viewSequence;
        lastAcknowledged = item.fingerprint;
      }
      item.resolve();
    }
  }
  async function prepareMove() {
    // Check again after the acknowledgement: a user can make one last edit
    // while the host processes the previous checkpoint.
    await flush(true);
    const latest = capture();
    if (latest && latest.fingerprint !== lastAcknowledged) await prepareMove();
  }
  function modePayload(mode) {
    cancelTimer();
    const captured = capture();
    return captured ? { ...captured.value, mode, runtimeClientId: clientId, viewSequence: ++sequence } : { mode };
  }
  return {
    clientId, schedule, flush, settle, prepareMove, modePayload,
    enable(value) { enabled = Boolean(value); if (!enabled) cancelTimer(); },
    reset() {
      cancelTimer(); lastAcknowledged = "";
      for (const item of pending.values()) item.reject(new Error("项目上下文已改变。"));
      pending.clear();
    }
  };
}
