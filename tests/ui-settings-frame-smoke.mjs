/**
 * Real Chromium + shipped Atlas in the host's opaque sandbox and CSP.
 * Uses the actual release frame-bridge.js, a synthetic parent host and synthetic key.
 * ATLAS_FRAME_BRIDGE=<release source> ATLAS_PLAYWRIGHT_MODULE=<entry> bun tests/ui-settings-frame-smoke.mjs
 */
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createHash } from "node:crypto";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { makeSettingsSaveFixture } from "./ui-settings-save-smoke.mjs";

assert.ok(process.env.ATLAS_FRAME_BRIDGE, "ATLAS_FRAME_BRIDGE must point to the actual host release source");
const { chromium } = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const repo = fileURLToPath(new URL("../", import.meta.url));
const output = process.env.ATLAS_UI_SCREENSHOTS || resolve(repo, "dist/settings-frame-qa");
await mkdir(output, { recursive: true });
const html = await readFile(resolve(repo, "web/atlas.html"), "utf8");
const bridge = await readFile(process.env.ATLAS_FRAME_BRIDGE, "utf8");
const sha = text => createHash("sha256").update(text).digest("hex");
// OpenIDEA v0.1.60 src-tauri/src/plugin_web.rs::HTML_CSP, without widening any permission.
const policy = "sandbox allow-scripts; default-src 'none'; " +
  "script-src openidea-plugin: http://openidea-plugin.localhost 'unsafe-inline' 'wasm-unsafe-eval'; " +
  "style-src openidea-plugin: http://openidea-plugin.localhost 'unsafe-inline'; " +
  "img-src openidea-plugin: http://openidea-plugin.localhost data: blob:; " +
  "font-src openidea-plugin: http://openidea-plugin.localhost data:; " +
  "media-src openidea-plugin: http://openidea-plugin.localhost data: blob:; " +
  "connect-src openidea-plugin: http://openidea-plugin.localhost data: blob:; form-action 'none'";
const child = html.replace(/<head\b[^>]*>/i, head => head +
  "<script>(" + bridge.trim().replace(/;$/, "").replace(/<\/script/gi, "<\\/script") + ")(null);</script>");
const fixture = makeSettingsSaveFixture();
function installParentHost(fixture) {
  const frame = document.getElementById("atlas-frame"), copy = value => structuredClone(value);
  const memory = window.__ATLAS_FRAME_TEST__ = {
    state: copy(fixture), globalConfig: copy(fixture.workspace.config.ai), secretSet: false, phases: []
  };
  const phase = (phase, message) => memory.phases.push({ phase, type: message.type, requestId: message.requestId });
  const update = (saved, secretUpdated) => ({ scope: "global", config: copy(memory.globalConfig),
    configurationSaved: saved, secretUpdated, apiSecretSet: memory.secretSet,
    overviewConfig: { configReady: Boolean(memory.globalConfig.endpoint && memory.globalConfig.model && memory.secretSet) } });
  const respond = (message, data) => {
    phase("host-replied", message);
    frame.contentWindow.postMessage({ tag: "openidea-view", text: JSON.stringify({
      requestId: message.requestId, type: message.type, ok: true, data
    }) }, "*");
  };
  memory.prepareHostResult = () => {
    memory.globalConfig.mode = "host-agent"; memory.globalConfig.providerId = "fixture-agent";
    memory.state.workspace.config.ai = copy(memory.globalConfig);
    const request = { id: "frame-host-result", projectId: memory.state.projectId, kind: "explain",
      question: "Synthetic source explanation", graphSnapshotId: memory.state.graph.snapshotId,
      anchors: [copy(memory.state.graph.nodes.find(node => node.id === "build").source)],
      status: "handed-off", createdAt: "2026-12-14T00:00:00Z", resultId: null, error: null };
    memory.state.workspace.requests.push(request);
    for (const message of [
      { type: "global-ai-config", data: { globalAiUpdate: update(true, false) } },
      { type: "state", data: copy(memory.state) }
    ]) frame.contentWindow.postMessage({ tag: "openidea-view", text: JSON.stringify({ ...message, ok: true }) }, "*");
  };
  window.addEventListener("message", event => {
    if (event.source !== frame.contentWindow || event.data?.tag !== "openidea-view" ||
        typeof event.data.text !== "string") return;
    let message;
    try { message = JSON.parse(event.data.text); } catch { return; }
    if (!message || typeof message.type !== "string" || typeof message.requestId !== "string") return;
    phase("host-received", message);
    const payload = message.payload || {};
    if (message.type === "save-ai-config") {
      memory.globalConfig = copy(payload.ai);
      const secretUpdated = typeof payload.secretValue === "string" && payload.secretValue.length > 0;
      if (secretUpdated) memory.secretSet = true;
      // No secret value, payload or user data is retained or logged.
      respond(message, { globalAiUpdate: update(true, secretUpdated) });
    } else if (message.type === "get-ai-config") {
      respond(message, { globalAiUpdate: update(true, false) });
    } else if (message.type === "select-node") {
      const node = memory.state.graph.nodes.find(item => item.id === payload.nodeId);
      respond(message, { node, source: { text: node?.source?.excerpt || "", path: node?.source?.path || "",
        range: node?.source?.range, available: Boolean(node?.source), historical: false },
        notes: memory.state.workspace.notes, analyses: memory.state.workspace.analyses });
    } else if (message.type === "save-note") {
      const node = memory.state.graph.nodes.find(item => item.id === payload.nodeId);
      if (!node?.source || !payload.title?.trim() || !payload.body?.trim()) throw new Error("INVALID_NOTE_FIXTURE");
      const rev = { id: "frame-note-revision", body: payload.body, createdAt: payload.createdAt, origin: "manual" };
      memory.state.workspace.notes.push({ id: "frame-note", title: payload.title, author: payload.author,
        scope: payload.scope, status: payload.status, tags: payload.tags, revisions: [rev],
        bindings: [{ id: "frame-note-binding", anchor: copy(node.source), revisionId: rev.id,
          migratedFrom: null, confirmedAt: payload.createdAt }], createdAt: payload.createdAt, updatedAt: payload.createdAt });
      memory.state.workspace.revision++; respond(message, copy(memory.state));
    } else if (message.type === "save-reading") {
      if (!payload.record?.title?.trim()) throw new Error("INVALID_READING_FIXTURE");
      memory.state.workspace.readings.push(copy(payload.record));
      memory.state.workspace.revision++; respond(message, copy(memory.state));
    } else if (message.type === "ai-import-result") {
      const request = memory.state.workspace.requests.find(item => item.id === payload.requestId);
      const result = JSON.parse(payload.resultText);
      if (request?.status !== "handed-off" || typeof result.title !== "string" || typeof result.markdown !== "string")
        throw new Error("INVALID_RESULT_FIXTURE");
      const analysis = { id: "frame-analysis", requestId: request.id, kind: request.kind,
        title: result.title, markdown: result.markdown, anchors: copy(request.anchors), graphSnapshotId: request.graphSnapshotId,
        status: "saved", origin: "host-agent", createdAt: "2026-12-14T00:00:00Z" };
      request.status = "completed"; request.resultId = analysis.id;
      memory.state.workspace.analyses.push(analysis); memory.state.workspace.revision++;
      respond(message, { ...copy(memory.state), request: copy(request), analysis });
    } else if (message.type === "ready") {
      memory.state.workspace.config.ai = copy(memory.globalConfig);
      memory.state.capabilities.apiSecretSet = memory.secretSet;
      respond(message, copy(memory.state));
    } else {
      respond(message, {});
    }
  });
}
const parent = "<!doctype html><html><body style='margin:0'><iframe id='atlas-frame' title='Atlas synthetic frame' " +
  "sandbox='allow-scripts' style='border:0;width:100vw;height:100vh'></iframe><script>(" +
  installParentHost.toString() + ")(" + JSON.stringify(fixture).replace(/</g, "\\u003c") + ");" +
  "document.getElementById('atlas-frame').src='/atlas.html';</script></body></html>";
const server = createServer((request, response) => {
  const pathname = new URL(request.url, "http://127.0.0.1").pathname;
  response.setHeader("Content-Type", "text/html; charset=utf-8");
  if (pathname === "/atlas.html") {
    response.setHeader("Content-Security-Policy", policy); response.end(child);
  } else if (pathname === "/") response.end(parent);
  else { response.writeHead(404); response.end(""); }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await chromium.launch({ headless: true, ...(process.env.ATLAS_BROWSER_EXECUTABLE ?
  { executablePath: process.env.ATLAS_BROWSER_EXECUTABLE } : {}) });
const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
const evidence = {
  scope: "Actual Chrome, generated Atlas HTML, actual OpenIDEA release frame bridge; synthetic parent host and key only",
  htmlSha256: sha(html), bridgeSha256: sha(bridge), frameSandbox: "allow-scripts", csp: policy,
  checks: [], consoleCodes: [], pageErrorCodes: [], phases: []
};
page.on("console", message => {
  if (/sandboxed.*allow-forms|allow-forms.*sandboxed|Blocked form submission/i.test(message.text()))
    evidence.consoleCodes.push("SANDBOX_FORM_BLOCKED");
});
page.on("pageerror", () => evidence.pageErrorCodes.push("UNCAUGHT_JS_ERROR"));
const check = (condition, code) => {
  evidence.checks.push({ code, passed: Boolean(condition) });
  assert.ok(condition, code); console.log("PASS " + code);
};
const count = (type = "save-ai-config") => page.evaluate(type => window.__ATLAS_FRAME_TEST__.phases
  .filter(item => item.phase === "host-received" && item.type === type).length, type);
const arrived = type => page.waitForFunction(type => window.__ATLAS_FRAME_TEST__.phases
  .some(item => item.phase === "host-received" && item.type === type), type, { timeout: 2000 }).catch(() => {});
let frame;
const attach = async () => {
  await page.locator("#atlas-frame").waitFor();
  frame = page.frames().find(candidate => candidate !== page.mainFrame());
  await frame.waitForFunction(() => document.getElementById("project-name")?.textContent === "atlas-ui-fixture");
};
const open = async () => {
  await frame.locator("#settings-open").click(); await frame.locator("#settings-dialog").waitFor();
};
const close = () => frame.locator("#settings-dialog [data-close-dialog]").click();
const confirmed = () => frame.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success");
try {
  await page.goto("http://127.0.0.1:" + server.address().port + "/");
  await attach();
  check(await page.locator("#atlas-frame").getAttribute("sandbox") === "allow-scripts" &&
    await frame.evaluate(() => Object.isFrozen(window.openidea)), "ACTUAL_HOST_BRIDGE_IN_OPAQUE_SANDBOX");
  await open();
  await frame.locator("#config-mode").selectOption("compatible-api");
  await frame.locator("#config-endpoint").fill("https://synthetic.invalid/v1");
  await frame.locator("#config-model").fill("frame-model-a");
  await frame.locator("#config-secret-value").fill("synthetic-frame-key");
  await frame.locator("#save-config").click();
  await page.waitForFunction(() => window.__ATLAS_FRAME_TEST__.phases
    .some(item => item.phase === "host-received" && item.type === "save-ai-config"), null, { timeout: 2000 }).catch(() => {});
  check(await count() === 1, "MODEL_SAVE_CLICK_REACHES_HOST");
  await confirmed();
  check(await frame.locator("#settings-dialog").isVisible() &&
    await frame.locator("#save-config").textContent() === "已保存" &&
    await frame.locator("#config-secret-value").inputValue() === "", "SAVE_RECEIPT_CONFIRMS_AND_CLEARS_KEY_DRAFT");
  await close(); await open();
  check(await frame.locator("#config-model").inputValue() === "frame-model-a" &&
    (await frame.locator("#api-secret-status").textContent()).includes("已保存"), "CLOSE_REOPEN_READS_SAVED_GLOBAL_MODEL");

  await frame.locator("#config-model").fill("frame-model-b");
  await frame.locator("#config-model").press("Enter"); await confirmed();
  check(await count() === 2 && await page.evaluate(() => window.__ATLAS_FRAME_TEST__.globalConfig.model === "frame-model-b"),
    "ENTER_IN_MODEL_INPUT_SAVES_ONCE");
  const beforeIgnored = await count();
  await frame.locator("#config-model").evaluate(input => {
    for (const options of [{ isComposing: true }, { keyCode: 229 }, { repeat: true }, { ctrlKey: true }])
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...options }));
    const textarea = document.createElement("textarea");
    input.form.append(textarea);
    textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    textarea.remove();
  });
  check(await count() === beforeIgnored, "IME_REPEAT_MODIFIED_ENTER_AND_TEXTAREA_DO_NOT_SAVE");
  await frame.locator("#config-model").fill("frame-model-c");
  await frame.locator("#save-config").press("Enter"); await confirmed();
  check(await count() === beforeIgnored + 1, "ENTER_ON_SAVE_BUTTON_SENDS_ONE_REQUEST");
  await close();
  await page.evaluate(() => { document.getElementById("atlas-frame").src = "/atlas.html?new-frame=1"; });
  await attach(); await open();
  check(await frame.locator("#config-model").inputValue() === "frame-model-c" &&
    await frame.locator("#config-mode").inputValue() === "compatible-api" &&
    (await frame.locator("#api-secret-status").textContent()).includes("已保存"),
    "NEW_FRAME_READS_PARENT_GLOBAL_STORE_WITHOUT_KEY_REENTRY");
  check(await page.evaluate(() => !window.__ATLAS_FRAME_TEST__.phases
    .some(item => ["ai-request", "overview-request"].includes(item.type))), "SETTINGS_NEVER_START_MODEL_REQUESTS");
  await close();
  await frame.locator('[data-tab="map"]').click();
  await frame.locator('.node-item[data-node-id="build"] .node-select').click();
  await frame.locator('[data-inspector="notes"]').click();
  await frame.locator("#new-note").click();
  await frame.locator("#note-title").fill("Synthetic frame note");
  await frame.locator("#note-body").fill("Synthetic note body");
  await frame.locator("#note-body").press("Enter");
  check(await count("save-note") === 0 && (await frame.locator("#note-body").inputValue()).includes("\n"),
    "NOTE_TEXTAREA_ENTER_KEEPS_NEWLINE");
  await frame.locator("#save-note").click(); await arrived("save-note");
  check(await count("save-note") === 1 && await page.evaluate(() => window.__ATLAS_FRAME_TEST__.state.workspace.notes.length === 1),
    "NOTE_SAVE_CLICK_REACHES_HOST");
  await frame.waitForFunction(() => document.getElementById("toast-region").textContent.includes("笔记修订已保存"));

  await frame.locator('[data-tab="records"]').click();
  await frame.locator("#reading-title").fill("Synthetic frame reading");
  await frame.locator("#reading-summary").fill("Synthetic reading summary");
  await frame.locator("#reading-summary").press("Enter");
  check(await count("save-reading") === 0 && (await frame.locator("#reading-summary").inputValue()).includes("\n"),
    "READING_TEXTAREA_ENTER_KEEPS_NEWLINE");
  await frame.locator("#save-reading").press("Enter"); await arrived("save-reading");
  check(await count("save-reading") === 1 && await page.evaluate(() => window.__ATLAS_FRAME_TEST__.state.workspace.readings.length === 1),
    "READING_SAVE_BUTTON_KEYBOARD_REACHES_HOST_ONCE");

  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.prepareHostResult());
  await frame.locator('[data-tab="map"]').click();
  await frame.locator('.node-item[data-node-id="build"] .node-select').click();
  await frame.locator('[data-inspector="analysis"]').click();
  await frame.locator('[data-ai-task-action="receive"][data-request-id="frame-host-result"]').click();
  await frame.locator("#ai-result-content").fill(JSON.stringify({ title: "Synthetic accepted result",
    markdown: "Synthetic verified result body", citations: [] }, null, 2));
  await frame.locator("#ai-result-content").press("Enter");
  check(await count("ai-import-result") === 0 && (await frame.locator("#ai-result-content").inputValue()).endsWith("\n"),
    "RESULT_JSON_ENTER_KEEPS_NEWLINE");
  await frame.locator("#confirm-ai-result").click(); await arrived("ai-import-result");
  check(await count("ai-import-result") === 1 && await page.evaluate(() => window.__ATLAS_FRAME_TEST__.state.workspace.analyses.length === 1),
    "MANUAL_AI_RESULT_CLICK_REACHES_HOST");
  await frame.locator("#ai-result-dialog").waitFor({ state: "hidden" });
  check((await frame.locator("#analysis-list").textContent()).includes("Synthetic accepted result"),
    "MANUAL_AI_RESULT_RECEIPT_CLOSES_DIALOG_AND_SHOWS_RESULT");
  check(evidence.consoleCodes.length === 0 && evidence.pageErrorCodes.length === 0, "NO_BLOCKED_FORM_OR_UNCAUGHT_JS");
  await page.screenshot({ path: resolve(output, "settings-sandbox-saved.png"), fullPage: true });
  evidence.passed = true;
} catch (error) {
  evidence.passed = false;
  evidence.failureCode = evidence.checks.find(item => !item.passed)?.code || error?.name || "HARNESS_ERROR";
  console.error("FAIL " + evidence.failureCode);
  process.exitCode = 1;
} finally {
  evidence.phases = await page.evaluate(() => window.__ATLAS_FRAME_TEST__?.phases || []).catch(() => []);
  await writeFile(resolve(output, "evidence.json"), JSON.stringify(evidence, null, 2) + "\n");
  console.log(JSON.stringify({ passed: evidence.passed, checks: evidence.checks.length,
    failureCode: evidence.failureCode, consoleCodes: evidence.consoleCodes, pageErrorCodes: evidence.pageErrorCodes }));
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
