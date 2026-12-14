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
    state: copy(fixture), globalConfig: copy(fixture.workspace.config.ai), secretSet: false, phases: [],
    holdSettings: false, pendingSettings: [], settingsScopes: [], projects: { [fixture.projectId]: copy(fixture) }
  };
  const phase = (phase, message) => memory.phases.push({ phase, type: message.type, requestId: message.requestId });
  const update = (saved, secretUpdated) => ({ scope: "global", config: copy(memory.globalConfig),
    configurationSaved: saved, secretUpdated, apiSecretSet: memory.secretSet,
    overviewConfig: { configReady: Boolean(memory.globalConfig.endpoint && memory.globalConfig.model && memory.secretSet) } });
  const emit = message => frame.contentWindow.postMessage({ tag: "openidea-view", text: JSON.stringify(message) }, "*");
  const respond = (message, data, error = null) => {
    phase("host-replied", message);
    emit({ requestId: message.requestId, type: message.type, ok: !error, ...(error ? { error } : { data }) });
  };
  const performSettings = (item, outcome = "success") => {
    const full = item.type === "save-config";
    if (outcome === "reject") {
      respond(item, null, { code: "SETTINGS_SAVE_FAILED", message: "合成设置保存失败，草稿保留。" }); return;
    }
    memory.globalConfig = copy(full ? item.payload.config.ai : item.payload.ai);
    const secretUpdated = item.hasSecret && outcome !== "secret-failed";
    if (secretUpdated) memory.secretSet = true;
    const owner = full ? item.projectState : null;
    if (owner) {
      owner.workspace.config = copy(item.payload.config); owner.workspace.revision++;
      owner.capabilities.backend = memory.globalConfig.mode; owner.capabilities.apiSecretSet = memory.secretSet;
      memory.projects[owner.projectId] = copy(owner);
      if (memory.state.projectId === owner.projectId && memory.state.projectRoot === owner.projectRoot) memory.state = copy(owner);
    }
    const globalAiUpdate = update(true, secretUpdated);
    if (["secret-failed", "refresh-failed"].includes(outcome)) {
      respond(item, null, {
        code: outcome === "secret-failed" ? "CONFIG_SAVED_SECRET_FAILED" : "CONFIG_SAVED_REFRESH_FAILED",
        message: outcome === "secret-failed" ? "合成密钥保存失败，输入保留。" : "合成目录刷新失败，输入保留。",
        globalAiUpdate,
        ...(owner ? { settingsUpdate: { projectId: owner.projectId, projectRoot: owner.projectRoot,
          revision: owner.workspace.revision, config: copy(owner.workspace.config), status: "stale",
          settingsRefreshPending: true, secretUpdated } } : {})
      }); return;
    }
    const data = full ? { ...copy(owner), globalAiUpdate,
      settingsSave: { configurationSaved: true, analysisSaved: true, globalModelSaved: true,
        secretUpdated, refreshCompleted: true } } : { globalAiUpdate };
    if (outcome === "missing-confirmation") delete data.settingsSave.refreshCompleted;
    respond(item, data);
  };
  memory.releaseSettings = outcome => performSettings(memory.pendingSettings.shift(), outcome);
  memory.broadcastGlobal = () => {
    memory.globalConfig.model = "out-of-order-global";
    emit({ type: "global-ai-config", ok: true, data: { globalAiUpdate: update(true, false) } });
  };
  memory.switchProject = projectId => {
    const next = copy(memory.state);
    next.projectId = next.workspace.config.projectId = projectId;
    next.projectRoot = projectId ? "/synthetic/" + projectId : "";
    next.workspace.config.ai = copy(memory.globalConfig); next.workspace.revision++;
    next.workspace.config.analysis.maxFiles = 7777;
    if (projectId) {
      next.graph.project.id = projectId; next.graph.project.root = next.projectRoot;
      for (const node of next.graph.nodes) if (node.source) node.source.projectId = projectId;
    } else {
      next.graph = null; next.status = "empty";
    }
    memory.state = next; emit({ type: "state", ok: true, data: copy(next) });
  };
  memory.restoreProject = () => { memory.state = copy(memory.projects[fixture.projectId]); };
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
    ]) emit({ ...message, ok: true });
  };
  window.addEventListener("message", event => {
    if (event.source !== frame.contentWindow || event.data?.tag !== "openidea-view" ||
        typeof event.data.text !== "string") return;
    let message;
    try { message = JSON.parse(event.data.text); } catch { return; }
    if (!message || typeof message.type !== "string" || typeof message.requestId !== "string") return;
    phase("host-received", message);
    const payload = message.payload || {};
    if (["save-config", "save-ai-config"].includes(message.type)) {
      const hasSecret = typeof payload.secretValue === "string" && payload.secretValue.length > 0;
      const publicPayload = copy(payload); delete publicPayload.secretValue;
      memory.settingsScopes.push({ type: message.type, projectId: payload.projectId || null,
        expectedRevision: payload.expectedRevision ?? null, hasModel: Boolean(payload.config?.ai || payload.ai),
        hasAnalysis: Boolean(payload.config?.analysis), analysisOnly: payload.analysisOnly === true,
        hasSecret, secretInConfig: Object.hasOwn(payload.config || {}, "secretValue") });
      // Pending requests retain only public settings and whether a synthetic key was supplied.
      const item = { requestId: message.requestId, type: message.type, payload: publicPayload,
        hasSecret, projectState: message.type === "save-config" ? copy(memory.state) : null };
      if (memory.holdSettings) memory.pendingSettings.push(item);
      else performSettings(item);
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
const count = (type = "save-config") => page.evaluate(type => window.__ATLAS_FRAME_TEST__.phases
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
  const button = frame.locator("#save-config"), status = frame.locator("#settings-status");
  const budget = frame.locator("#config-max-files");
  check(await frame.locator("#save-analysis-config").count() === 0 &&
    await frame.locator("#settings-form .form-actions button").count() === 1 &&
    await button.textContent() === "保存配置" && await button.getAttribute("type") === "button",
    "ONE_EXPLICIT_SETTINGS_SAVE_BUTTON");
  check(await button.evaluate(node => {
    const button = node.getBoundingClientRect(), footer = node.closest(".form-actions").getBoundingClientRect();
    return button.right > footer.left + footer.width * 0.8 && button.left > footer.left + footer.width / 2 &&
      button.bottom <= footer.bottom;
  }), "SINGLE_SAVE_BUTTON_STAYS_BOTTOM_RIGHT");
  await frame.locator("#config-mode").selectOption("compatible-api");
  await frame.locator("#config-endpoint").fill("https://synthetic.invalid/v1");
  await frame.locator("#config-model").fill("frame-model-a");
  await frame.locator("#config-secret-value").fill("synthetic-frame-key");
  await frame.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  await budget.fill("1200"); await button.click();
  await arrived("save-config");
  check(await count() === 1 && await count("save-ai-config") === 0 && await page.evaluate(() => {
    const memory = window.__ATLAS_FRAME_TEST__, scope = memory.settingsScopes.at(-1);
    return scope.hasModel && scope.hasAnalysis && !scope.analysisOnly && scope.hasSecret && !scope.secretInConfig &&
      scope.projectId === memory.state.projectId && scope.expectedRevision === memory.state.workspace.revision - 1 &&
      memory.globalConfig.model === "frame-model-a" && memory.state.workspace.config.analysis.maxFiles === 1200;
  }), "ONE_REQUEST_SAVES_GLOBAL_MODEL_AND_PROJECT_BUDGET");
  await confirmed();
  check(await status.textContent() === "保存成功" && await button.textContent() === "保存配置" &&
    await frame.locator("#config-secret-value").inputValue() === "" &&
    await frame.locator("#settings-dialog").isVisible(), "COMPLETE_RECEIPT_HAS_ONLY_SHORT_SUCCESS");
  await page.screenshot({ path: resolve(output, "settings-unified-saved.png"), fullPage: true });
  await close(); await open();
  check(await frame.locator("#config-model").inputValue() === "frame-model-a" && await budget.inputValue() === "1200",
    "CLOSE_REOPEN_READS_BOTH_SAVED_SCOPES");

  await frame.locator("#config-model").fill("frame-model-b");
  await frame.locator("#config-model").press("Enter"); await confirmed();
  check(await count() === 2, "ENTER_IN_MODEL_INPUT_SAVES_ONCE");
  await budget.fill("1400"); await budget.press("Enter"); await confirmed();
  check(await count() === 3 && await page.evaluate(() => window.__ATLAS_FRAME_TEST__.state.workspace.config.analysis.maxFiles === 1400),
    "ENTER_IN_BUDGET_INPUT_SAVES_BOTH_SCOPES_ONCE");
  const beforeIgnored = await count();
  await frame.locator("#config-model").evaluate(input => {
    for (const options of [{ isComposing: true }, { keyCode: 229 }, { repeat: true }, { ctrlKey: true }])
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...options }));
    const textarea = document.createElement("textarea"); input.form.append(textarea);
    textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })); textarea.remove();
  });
  check(await count() === beforeIgnored, "IME_REPEAT_MODIFIED_ENTER_AND_TEXTAREA_DO_NOT_SAVE");
  await button.press("Enter"); await confirmed();
  check(await count() === beforeIgnored + 1, "ENTER_ON_SAVE_BUTTON_SENDS_ONE_REQUEST");

  await page.evaluate(() => { window.__ATLAS_FRAME_TEST__.holdSettings = true; });
  await frame.locator("#config-model").fill("pending-model");
  await frame.locator("#config-secret-value").fill("synthetic-pending-key");
  await budget.fill("1600");
  const beforePending = await count(); await button.click(); await arrived("save-config");
  check(await button.isDisabled() && await status.getAttribute("data-state") === "saving" &&
    await status.textContent() !== "保存成功", "WAITING_FOR_BOTH_SCOPES_DOES_NOT_REPORT_SUCCESS");
  await button.evaluate(node => node.dispatchEvent(new MouseEvent("click", { bubbles: true })));
  await frame.locator("#config-model").press("Enter");
  check(await count() === beforePending + 1 &&
    await page.evaluate(() => window.__ATLAS_FRAME_TEST__.pendingSettings.length === 1), "BUSY_CLICK_AND_ENTER_DO_NOT_DUPLICATE");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.broadcastGlobal());
  check(await status.getAttribute("data-state") === "saving" &&
    !(await frame.locator("#ai-backend-description").textContent()).includes("out-of-order-global"),
    "GLOBAL_ONLY_PUSH_CANNOT_COMPLETE_OR_ROLL_BACK_UNIFIED_SAVE");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings("reject"));
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("SETTINGS_SAVE_FAILED"));
  check(await status.getAttribute("data-state") === "error" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-pending-key" && await budget.inputValue() === "1600",
    "FAILED_SAVE_KEEPS_MODEL_KEY_AND_BUDGET_DRAFTS");

  await button.click();
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings("secret-failed"));
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("CONFIG_SAVED_SECRET_FAILED"));
  check(await status.getAttribute("data-state") === "error" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-pending-key" && await budget.inputValue() === "1600" &&
    (await frame.locator("#ai-backend-description").textContent()).includes("pending-model"),
    "PARTIAL_KEY_FAILURE_UPDATES_CONFIRMED_STATE_WITHOUT_CLEARING_DRAFTS");
  await button.click();
  check(await page.evaluate(() => {
    const memory = window.__ATLAS_FRAME_TEST__;
    return memory.settingsScopes.at(-1).expectedRevision === memory.state.workspace.revision;
  }), "RETRY_USES_PROJECT_REVISION_FROM_PARTIAL_RECEIPT");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings("refresh-failed"));
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("CONFIG_SAVED_REFRESH_FAILED"));
  check(await status.getAttribute("data-state") === "error" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-pending-key", "REFRESH_FAILURE_NEVER_REPORTS_COMPLETE_SUCCESS");
  await button.click();
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings("missing-confirmation"));
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("尚未确认全部配置"));
  check(await status.getAttribute("data-state") === "error" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-pending-key", "INCOMPLETE_SUCCESS_RECEIPT_KEEPS_DRAFTS");
  await button.click(); await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings()); await confirmed();
  check(await frame.locator("#config-secret-value").inputValue() === "" && await status.textContent() === "保存成功",
    "RETRY_ONLY_CLEARS_KEY_AFTER_COMPLETE_CONFIRMATION");

  await frame.locator("#config-model").fill("submitted-model");
  await frame.locator("#config-secret-value").fill("synthetic-submitted-key");
  await budget.fill("1800"); await button.click();
  await frame.locator("#config-model").fill("newer-model-draft");
  await frame.locator("#config-secret-value").fill("synthetic-newer-key");
  await budget.fill("2000");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings());
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("提交后的新修改"));
  check(await status.getAttribute("data-state") !== "success" &&
    await frame.locator("#config-model").inputValue() === "newer-model-draft" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-newer-key" && await budget.inputValue() === "2000" &&
    await page.evaluate(() => window.__ATLAS_FRAME_TEST__.globalConfig.model === "submitted-model" &&
      window.__ATLAS_FRAME_TEST__.state.workspace.config.analysis.maxFiles === 1800),
    "LATE_SUCCESS_PRESERVES_NEW_MODEL_KEY_AND_BUDGET_EDITS");
  await button.click(); await budget.fill("2200");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings());
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("提交后的新修改"));
  check(await frame.locator("#config-secret-value").inputValue() === "" && await budget.inputValue() === "2200" &&
    await status.getAttribute("data-state") !== "success",
    "ONLY_UNCHANGED_MODEL_DRAFT_CLEARS_WHEN_BUDGET_EDIT_IS_NEWER");
  await button.click(); await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings()); await confirmed();

  await frame.locator("#config-model").fill("saved-from-project-a");
  await frame.locator("#config-secret-value").fill("synthetic-project-key");
  await budget.fill("2400"); await button.click();
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.switchProject("project-b"));
  await frame.waitForFunction(() => document.getElementById("project-path").textContent.includes("project-b"));
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings());
  await frame.waitForFunction(() => document.getElementById("settings-status").textContent.includes("项目已切换"));
  check(await budget.inputValue() === "7777" && await status.getAttribute("data-state") !== "success" &&
    await frame.locator("#config-secret-value").inputValue() === "synthetic-project-key" &&
    (await frame.locator("#project-path").textContent()).includes("project-b") &&
    (await frame.locator("#ai-backend-description").textContent()).includes("saved-from-project-a"),
    "LATE_PROJECT_A_RECEIPT_ONLY_UPDATES_GLOBAL_MODEL_NOT_PROJECT_B");
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.switchProject(""));
  await frame.locator("#config-model").fill("saved-without-project"); await button.click();
  await page.evaluate(() => window.__ATLAS_FRAME_TEST__.releaseSettings()); await confirmed();
  check(await count("save-ai-config") === 1 && await budget.isDisabled() &&
    await frame.locator("#config-metadata").isDisabled() && await frame.locator("#restore-analysis-budgets").isDisabled() &&
    await page.evaluate(() => {
      const scope = window.__ATLAS_FRAME_TEST__.settingsScopes.at(-1);
      return scope.type === "save-ai-config" && scope.hasModel && !scope.hasAnalysis && scope.projectId === null && scope.expectedRevision === null;
    }), "SAME_BUTTON_SAVES_GLOBAL_ONLY_WITHOUT_PROJECT");
  await close();
  await page.evaluate(() => {
    window.__ATLAS_FRAME_TEST__.restoreProject(); window.__ATLAS_FRAME_TEST__.holdSettings = false;
    document.getElementById("atlas-frame").src = "/atlas.html?new-frame=1";
  });
  await attach(); await open();
  check(await frame.locator("#config-model").inputValue() === "saved-without-project" &&
    await frame.locator("#config-max-files").inputValue() === "2400" &&
    (await frame.locator("#api-secret-status").textContent()).includes("已保存"),
    "NEW_FRAME_READS_GLOBAL_MODEL_AND_ORIGINAL_PROJECT_BUDGET");
  check(await page.evaluate(() => !window.__ATLAS_FRAME_TEST__.phases
    .some(item => ["ai-request", "overview-request"].includes(item.type))), "SETTINGS_NEVER_START_MODEL_REQUESTS");
  await page.setViewportSize({ width: 390, height: 780 });
  check(await frame.locator("#save-config").evaluate(node => {
    const button = node.getBoundingClientRect(), footer = node.closest(".form-actions").getBoundingClientRect();
    const dialog = node.closest("dialog");
    return dialog.getBoundingClientRect().width <= innerWidth && dialog.scrollWidth <= dialog.clientWidth + 1 &&
      button.right > footer.left + footer.width * 0.8 && button.bottom <= footer.bottom;
  }), "NARROW_DIALOG_KEEPS_SAVE_BOTTOM_RIGHT_WITHOUT_OVERFLOW");
  await page.screenshot({ path: resolve(output, "settings-unified-narrow.png"), fullPage: true });
  await page.setViewportSize({ width: 1360, height: 900 });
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
  await page.screenshot({ path: resolve(output, "failure.png"), fullPage: true }).catch(() => {});
  process.exitCode = 1;
} finally {
  evidence.phases = await page.evaluate(() => window.__ATLAS_FRAME_TEST__?.phases || []).catch(() => []);
  await writeFile(resolve(output, "evidence.json"), JSON.stringify(evidence, null, 2) + "\n");
  console.log(JSON.stringify({ passed: evidence.passed, checks: evidence.checks.length,
    failureCode: evidence.failureCode, consoleCodes: evidence.consoleCodes, pageErrorCodes: evidence.pageErrorCodes }));
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
