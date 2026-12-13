/**
 * Detached plugin-frame regression experiment.
 *
 * Runs real Atlas assets with the unmodified OpenIDEA frame-bridge.js in a
 * sandbox="allow-scripts" iframe. The host and asset servers use different
 * loopback origins. Moving the same iframe into window.open() forces a new
 * frame document. CSS/ESM request failure is deliberately injected only after
 * detachment; this is NOT a claim that Chromium reproduces WebView2 #5787.
 * Run with Node on Windows; Bun is only used to bundle the production helper.
 *
 * Required: ATLAS_FRAME_BRIDGE_PATH
 * Optional: ATLAS_UI_ASSET_ROOT (../web), ATLAS_UI_BASELINE_ENTRY (index.html),
 * ATLAS_UI_CANDIDATE_ENTRY (atlas.html), ATLAS_DETACHED_PHASE (all|resources|baseline),
 * ATLAS_HOST_WINDOW_HELPER_PATH (production popupFrame.ts), ATLAS_HOST_POPUP_SCRIPT_PATH,
 * ATLAS_BUN_EXECUTABLE (only used to bundle the production TypeScript helper),
 * ATLAS_DETACHED_REPORT, ATLAS_PLAYWRIGHT_MODULE, ATLAS_BROWSER_EXECUTABLE.
 */
import assert from "node:assert/strict";
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { dirname, resolve, relative, isAbsolute, extname } from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { makeFixture } from "./ui-fixture.js";

const repo = fileURLToPath(new URL("../", import.meta.url));
const assetRoot = resolve(process.env.ATLAS_UI_ASSET_ROOT || resolve(repo, "web"));
const bridgePath = process.env.ATLAS_FRAME_BRIDGE_PATH;
assert(bridgePath, "ATLAS_FRAME_BRIDGE_PATH must name the real host frame-bridge.js");
const bridge = await readFile(bridgePath, "utf8");
const phase = process.env.ATLAS_DETACHED_PHASE || "resources";
assert(["baseline", "resources", "all"].includes(phase), "Unknown ATLAS_DETACHED_PHASE");
const reportPath = resolve(process.env.ATLAS_DETACHED_REPORT || resolve(repo, "dist/ui-detached-window/report.json"));
const report = {
  generatedAt: new Date().toISOString(),
  kind: "isolated-browser-experiment",
  faultInjected: "Abort external CSS/ESM requests after the plugin iframe moves into the popup.",
  nativeWebView2Verified: false,
  sandbox: "allow-scripts",
  frameBridgePath: bridgePath,
  frameBridgeSha256: createHash("sha256").update(bridge).digest("hex"),
  assetRoot, phase, scenarios: [], status: "running"
};
const { chromium } = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
let helperBundle = "", popupBridge = "";
if (phase === "all") {
  const helperPath = process.env.ATLAS_HOST_WINDOW_HELPER_PATH;
  assert(helperPath, "Full verification requires the real production popupFrame.ts");
  const popupPath = process.env.ATLAS_HOST_POPUP_SCRIPT_PATH || resolve(dirname(helperPath), "../../public/tool-window.js");
  const helperSource = await readFile(helperPath, "utf8");
  popupBridge = await readFile(popupPath, "utf8");
  const bun = process.env.ATLAS_BUN_EXECUTABLE || (typeof Bun !== "undefined" ? process.execPath : "bun");
  const build = "const r=await Bun.build({entrypoints:[" + JSON.stringify(helperPath) +
    "],target:'browser',format:'esm',write:false});if(!r.success)throw new Error(r.logs.join('\\n'));" +
    "process.stdout.write(await r.outputs[0].text());";
  const result = await promisify(execFile)(bun, ["-e", build], { timeout: 60000, maxBuffer: 1024 * 1024 });
  helperBundle = result.stdout;
  assert(helperBundle.includes("postToFrame") && helperBundle.includes("bindFrameMessages") &&
    helperBundle.includes("registerFrameDocument") && helperBundle.includes("prepareFrameMove"), "Production helper must expose its real lifecycle operations");
  report.hostPatch = { helperPath, popupPath,
    helperSha256: createHash("sha256").update(helperSource).digest("hex"),
    popupSha256: createHash("sha256").update(popupBridge).digest("hex") };
}
const mime = name => ({ ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8", ".svg": "image/svg+xml" })[extname(name)] || "application/octet-stream";
async function serve(fetch) {
  const server = createServer(async (request, response) => {
    try {
      const result = await fetch(new Request("http://127.0.0.1:" + server.address().port + request.url));
      response.writeHead(result.status, Object.fromEntries(result.headers));
      response.end(Buffer.from(await result.arrayBuffer()));
    } catch (error) { response.writeHead(500); response.end(String(error)); }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  return { url: new URL("http://127.0.0.1:" + server.address().port + "/"), stop() {
    server.closeAllConnections(); server.close();
  } };
}
let assetOrigin;
const assetServer = await serve(async request => {
  const pathname = decodeURIComponent(new URL(request.url).pathname).replace(/^\/+/, "");
  const file = resolve(assetRoot, pathname || "index.html"), rel = relative(assetRoot, file);
  if (rel.startsWith("..") || isAbsolute(rel)) return new Response("Not found", { status: 404 });
  try {
    let bytes = await readFile(file);
    const headers = { "Content-Type": mime(file), "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff" };
    if (file.endsWith(".html")) {
      const html = bytes.toString("utf8");
      const head = /<head\b[^>]*>/i.exec(html);
      assert(head, "The test page must have a head");
      const at = head.index + head[0].length;
      const firstScript = "<script>(" + bridge.trim().replace(/;$/, "") + ")(null);</script>";
      bytes = html.slice(0, at) + firstScript + html.slice(at);
      // Equivalent plugin restrictions, with the local test asset origin in
      // place of the production custom scheme. No allow-same-origin is added.
      headers["Content-Security-Policy"] = "sandbox allow-scripts; default-src 'none'; script-src " +
        assetOrigin + " 'unsafe-inline' 'wasm-unsafe-eval'; style-src " + assetOrigin +
        " 'unsafe-inline'; img-src " + assetOrigin + " data: blob:; font-src " + assetOrigin +
        " data:; media-src " + assetOrigin + " data: blob:; connect-src " + assetOrigin +
        " data: blob:; form-action 'none'";
    }
    return new Response(bytes, { headers });
  } catch (error) {
    return new Response(String(error), { status: 404 });
  }
});
assetOrigin = assetServer.url.origin;
const hostStyle = "<style>html,body,#root{height:100%;margin:0}#surface{height:100%}iframe{display:block;width:100%;height:100%;border:0}</style>";
const popupScript = [
  'window.addEventListener("message", event => window.opener.__ATLAS_DETACHED__.observe("popup", event));',
  'window.opener.__ATLAS_DETACHED__.attachPopup(window);'
].join("\n");
const hostServer = await serve(async request => {
  const path = new URL(request.url).pathname;
  if (path === "/popup-frame.js") return new Response(helperBundle,
    { headers: { "Content-Type": "text/javascript; charset=utf-8", "Cache-Control": "no-store" } });
  if (path === "/tool-window.js") return new Response(popupBridge,
    { headers: { "Content-Type": "text/javascript; charset=utf-8", "Cache-Control": "no-store" } });
  if (path === "/tool-window.html") return new Response("<!doctype html><html><head><title>Atlas detached test</title>" +
    hostStyle + (helperBundle ? '<script src="/tool-window.js"></script>' : "") +
    "</head><body><div id=root></div><script>" + popupScript + "</script></body></html>",
    { headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" } });
  return new Response("<!doctype html><html><head><title>Atlas workbench test</title>" + hostStyle +
    "</head><body><div id=root></div></body></html>", { headers: { "Content-Type": "text/html; charset=utf-8" } });
});
const hostOrigin = hostServer.url.origin;
report.origins = { host: hostOrigin, assets: assetOrigin };
console.log("Launching detached-window experiment: " + phase);
const browser = await chromium.launch({ headless: true,
  ...(process.env.ATLAS_BROWSER_EXECUTABLE ? { executablePath: process.env.ATLAS_BROWSER_EXECUTABLE } : {}) });
let failure;

async function setupHost(page, entry, fixedHostBridge = false) {
  const fixture = makeFixture();
  fixture.capabilities.windowModes = ["window", "float", "dockPinned"];
  fixture.capabilities.runtimeViewCheckpoint = true;
  fixture.workspace.view.expanded = ["root", "pkg", "lib", "index", "store"];
  await page.goto(hostOrigin + "/workbench");
  await page.evaluate(async ({ fixture, assetUrl, popupUrl, helperUrl, fixedHostBridge }) => {
    const helper = fixedHostBridge ? await import(helperUrl) : null;
    const frame = document.createElement("iframe");
    frame.id = "atlas";
    frame.setAttribute("sandbox", "allow-scripts");
    const surface = document.createElement("div");
    surface.id = "surface"; surface.append(frame);
    const memory = { mode: "dockPinned", fixture, loads: [], observed: [], handled: [], replies: [],
      rejected: [], popup: null, dark: false, runtimeView: null, client: null, sequence: 0,
      moves: [], moveErrors: [], saves: 0, savedA: null, savedRevision: null, checkpointAcks: 0,
      holdCheckpoints: false, pendingReplies: [], nativeNextSelection: null };
    let unregisterPopup = null, popupAttached = null;
    const read = event => {
      const envelope = event.data;
      if (!envelope || envelope.tag !== "openidea-view" || event.source !== frame.contentWindow) return null;
      let request = null;
      if (typeof envelope.text === "string") {
        try { request = JSON.parse(envelope.text); } catch {}
      }
      return { envelope, request };
    };
    const observe = (owner, event) => {
      const value = read(event);
      if (!value) return;
      memory.observed.push({ owner, mode: memory.mode, request: value.request,
        type: typeof value.envelope.text === "string" ? "text" : Object.keys(value.envelope).join(",") });
    };
    const post = message => {
      const envelope = { tag: "openidea-view", ...message };
      if (helper) helper.postToFrame(frame, envelope);
      else frame.contentWindow?.postMessage(envelope, "*");
    };
    const sendTheme = dark => {
      memory.dark = dark;
      post({ theme: { dark, vars: { "--openidea-bg": dark ? "#101b2c" : "#f5f6f7",
        "--openidea-fg": dark ? "#edf4ff" : "#24292f", "--openidea-accent": dark ? "#7fc6a2" : "#257458" } } });
    };
    const capture = payload => {
      if (payload.projectId !== fixture.projectId || payload.projectRoot !== fixture.projectRoot ||
          payload.expectedSnapshotId !== fixture.graph.snapshotId || payload.runtimeClientId !== memory.client ||
          payload.viewSequence <= memory.sequence) throw new Error("stale or mismatched runtime handoff");
      memory.sequence = payload.viewSequence;
      memory.runtimeView = structuredClone({ projectId: payload.projectId, projectRoot: payload.projectRoot,
        expectedSnapshotId: payload.expectedSnapshotId, view: payload.view, viewDirty: payload.viewDirty, ui: payload.ui });
    };
    const respond = (request, data) => {
      memory.replies.push({ requestId: request.requestId, type: request.type,
        fromOwner: helper && frame.ownerDocument !== document ? "popup" : "main", mode: memory.mode });
      if (request.type === "runtime-view-checkpoint") memory.checkpointAcks++;
      post({ text: JSON.stringify({ requestId: request.requestId, type: request.type, ok: true, data }) });
    };
    const onMessage = event => {
      const owner = event.currentTarget === window ? "main" : "popup";
      observe(owner, event);
      const value = read(event);
      if (!value?.request) return;
      const request = value.request, payload = request.payload || {};
      memory.handled.push({ owner, mode: memory.mode, request, at: performance.now() });
      let data;
      if (request.type === "ready" || request.type === "refresh") {
        if (request.type === "ready" && payload.runtimeClientId !== memory.client) {
          memory.client = payload.runtimeClientId; memory.sequence = 0;
        }
        data = { ...fixture, ...(request.type === "ready" ? { runtimeView: memory.runtimeView } : {}) };
      } else if (request.type === "runtime-view-checkpoint") {
        try { capture(payload); } catch (error) { memory.rejected.push({ request, error: String(error) }); return; }
        data = { projectId: fixture.projectId, runtimeClientId: payload.runtimeClientId,
          viewSequence: payload.viewSequence, status: "cached" };
        if (memory.holdCheckpoints) { memory.pendingReplies.push({ request, data }); return; }
      } else if (request.type === "save-view") {
        if (payload.projectId !== fixture.projectId || payload.expectedRevision !== fixture.workspace.revision)
          { memory.rejected.push(request); return; }
        fixture.workspace.view = structuredClone(payload.view);
        fixture.workspace.revision++; memory.saves++;
        memory.savedA = structuredClone(fixture.workspace.view); memory.savedRevision = fixture.workspace.revision;
        data = fixture;
      } else if (request.type === "select-node") {
        if (payload.projectId !== fixture.projectId || payload.expectedSnapshotId !== fixture.graph.snapshotId)
          { memory.rejected.push(request); return; }
        const node = fixture.graph.nodes.find(node => node.id === payload.nodeId);
        data = { projectId: fixture.projectId, node,
          source: { text: "// detached-roundtrip-" + memory.mode + "\n" + (node?.source?.excerpt || ""),
            path: node?.source?.path || "", range: node?.source?.range,
            available: Boolean(node?.source), historical: false }, notes: [], analyses: [] };
      } else if (request.type === "set-window-mode") {
        try { if (payload.view) capture(payload); } catch (error)
          { memory.rejected.push({ request, error: String(error) }); return; }
        if (payload.projectId !== fixture.projectId) { memory.rejected.push(request); return; }
        data = { projectId: fixture.projectId, mode: payload.mode, status: "requested", message: "test mode requested" };
      } else if (request.type === "file-focus-applied") data = { projectId: fixture.projectId, status: "acknowledged" };
      else return;
      respond(request, data);
      if (helper && request.type === "set-window-mode") {
        queueMicrotask(() => changeMode(payload.mode, "atlas-button").catch(error => memory.moveErrors.push(String(error))));
      } else if (helper && request.type === "select-node" && memory.nativeNextSelection) {
        const mode = memory.nativeNextSelection; memory.nativeNextSelection = null;
        // Simulated native title-bar/menu request made as soon as the actual
        // selection reaches the host. It sends no Atlas set-window-mode and
        // does not wait for the 250 ms background checkpoint timer.
        queueMicrotask(() => changeMode(mode, "native-menu-immediate").catch(error => memory.moveErrors.push(String(error))));
      }
    };
    if (helper) helper.bindFrameMessages(frame, onMessage);
    else window.addEventListener("message", onMessage);
    frame.addEventListener("load", () => {
      memory.loads.push({ owner: frame.ownerDocument === document ? "main" : "popup", mode: memory.mode });
      sendTheme(memory.dark);
    });
    async function changeMode(mode, reason = "test-control") {
      const move = { mode, reason, from: memory.mode, requestedAt: performance.now(), loadsBefore: memory.loads.length };
      memory.moves.push(move);
      surface.inert = true;
      try {
        if (helper) await helper.prepareFrameMove(frame);
        move.confirmedAt = performance.now(); move.checkpointSequence = memory.sequence;
        move.view = structuredClone(memory.runtimeView);
        if (mode === "window") {
          await new Promise((resolve, reject) => {
            popupAttached = resolve;
            const opened = window.open(popupUrl, "_blank", "width=1280,height=850");
            if (!opened) { popupAttached = null; reject(new Error("popup blocked")); }
          });
        } else {
          const popup = memory.popup;
          memory.mode = mode;
          const root = document.getElementById("root");
          if (surface.parentElement !== root) root.append(surface);
          // Keep the canvas dimensions constant so the test can compare the
          // exact saved transform rather than a responsive viewport adjustment.
          surface.style.cssText = mode === "float" ? "position:fixed;inset:0;width:100%;height:100%" : "";
          unregisterPopup?.(); unregisterPopup = null; memory.popup = null; popup?.close();
        }
        move.committedAt = performance.now();
      } finally { surface.inert = false; }
    }
    window.__ATLAS_DETACHED__ = {
      observe,
      attachPopup(popup) {
        memory.popup = popup; memory.mode = "window";
        if (helper) unregisterPopup = helper.registerFrameDocument(popup.document);
        surface.style.cssText = "";
        popup.document.getElementById("root").append(surface);
        const done = popupAttached; popupAttached = null; done?.();
      },
      detach() { window.open(popupUrl, "_blank", "width=1280,height=850"); },
      requestNative(mode) { return changeMode(mode, "native-menu").then(() => ({ ok: true }),
        error => ({ ok: false, error: String(error) })); },
      armNativeMove(mode) { memory.nativeNextSelection = mode; memory.holdCheckpoints = true; },
      releaseCheckpoints() {
        memory.holdCheckpoints = false;
        for (const item of memory.pendingReplies.splice(0)) respond(item.request, item.data);
      },
      pushState() { post({ text: JSON.stringify({ type: "state", ok: true, data: fixture }) }); },
      repeatReadyWithSavedView() {
        // A same-document late state deliberately includes old A. The app
        // must not consume it after its initial restoration.
        post({ text: JSON.stringify({ type: "state", ok: true, data: { ...fixture,
          runtimeView: { ...memory.runtimeView, view: memory.savedA, viewDirty: false } } }) });
      },
      sendTheme,
      sendDirectTheme(dark) {
        frame.contentWindow?.postMessage({ tag: "openidea-view", theme: { dark, vars: {} } }, "*");
      },
      snapshot() {
        return { mode: memory.mode, loads: memory.loads, observed: memory.observed, handled: memory.handled,
          replies: memory.replies, rejected: memory.rejected, sandbox: frame.getAttribute("sandbox"),
          runtimeView: memory.runtimeView, savedA: memory.savedA, savedRevision: memory.savedRevision,
          workspaceView: fixture.workspace.view, revision: fixture.workspace.revision, saves: memory.saves,
          moves: memory.moves, moveErrors: memory.moveErrors, checkpointAcks: memory.checkpointAcks,
          heldCheckpointReplies: memory.pendingReplies.length };
      }
    };
    frame.src = assetUrl;
    document.getElementById("root").append(surface);
  }, { fixture, assetUrl: assetOrigin + "/" + entry, popupUrl: hostOrigin + "/tool-window.html",
    helperUrl: hostOrigin + "/popup-frame.js", fixedHostBridge });
}
async function measurements(page) {
  return page.frameLocator("#atlas").locator(".brand-mark").evaluate(logo => {
    const rect = logo.getBoundingClientRect();
    let rules = 0;
    for (const sheet of document.styleSheets) {
      try { rules += sheet.cssRules.length; } catch {}
    }
    return { logo: { width: rect.width, height: rect.height },
      appDisplay: getComputedStyle(document.querySelector(".app-shell")).display,
      stylesheets: document.styleSheets.length, rules, theme: document.documentElement.dataset.theme || null,
      projectName: document.getElementById("project-name")?.textContent,
      bridgePresent: Boolean(window.openidea && Object.isFrozen(window.openidea)),
      location: location.href, origin: location.origin };
  });
}
async function waitStableFrame(page) {
  const frame = page.frameLocator("#atlas");
  await frame.locator(".brand-mark").waitFor({ state: "visible" });
  await frame.locator("body").evaluate(() => new Promise(resolve => {
    if (document.readyState === "complete") resolve();
    else window.addEventListener("load", resolve, { once: true });
  }));
}
async function selectAndRead(page, mode, nodeId) {
  const frame = page.frameLocator("#atlas");
  await frame.locator("#project-name").filter({ hasText: "atlas-ui-fixture" }).waitFor();
  await frame.locator('[data-tab="map"]').click();
  await frame.locator('.node-item[data-node-id="' + nodeId + '"] .node-select').click();
  // This marker only exists in the host's select-node response, not the graph
  // fixture. Seeing it proves the frame accepted and rendered the reply.
  await frame.locator("#source-code").filter({ hasText: "detached-roundtrip-" + mode }).waitFor();
}
function viewFromDom() {
  const $ = id => document.getElementById(id);
  // Matrix arithmetic can differ at floating-point machine precision after
  // keepNodePosition(). Compare at one millionth of a graph/pixel unit.
  const transform = value => value?.replace(/[+-]?\d+(?:\.\d+)?(?:e[+-]?\d+)?/gi,
    raw => String(Number(Number(raw).toFixed(6)))) || null;
  return {
    tab: document.querySelector("[data-tab].active")?.dataset.tab,
    selectedNode: document.querySelector(".node-item.active")?.dataset.nodeId || null,
    selectedNodes: [...document.querySelectorAll(".graph-node[aria-pressed=true]")].map(node => node.dataset.nodeId).sort(),
    kind: $("kind-filter").value, edgeKind: $("edge-filter").value,
    candidates: $("show-candidates").checked, allEdges: $("show-all-edges").checked,
    query: $("node-search").value, transform: transform($("graph-transform").getAttribute("transform")),
    zoom: $("zoom-label").textContent, dirty: $("footer-dirty").textContent,
    inspector: document.querySelector("[data-inspector].active")?.dataset.inspector,
    inspectorTitle: $("inspector-title").textContent, relationVisible: !$("relation-panel").hidden,
    highlightedKind: document.querySelector("[data-legend-edge][aria-pressed=true]")?.dataset.legendEdge || null,
    maximized: document.querySelector(".app-shell").classList.contains("canvas-maximized"),
    writePosition: transform(document.querySelector('.graph-node[data-node-id="write"]')?.getAttribute("transform"))
  };
}
async function currentView(page) {
  return page.frameLocator("#atlas").locator("body").evaluate(viewFromDom);
}
async function unchangedView(page, expected, label) {
  await page.frameLocator("#atlas").locator("#project-name").filter({ hasText: "atlas-ui-fixture" }).waitFor();
  await page.frameLocator("#atlas").locator("body").evaluate(() => new Promise(resolve =>
    requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const actual = await currentView(page);
  assert.deepEqual(actual, expected, label + ": reload must preserve B without reselecting or reopening the map");
  return actual;
}
async function verifyFixedHost(main, scenario, screenshotPath) {
  const docked = main.frameLocator("#atlas");
  // Persist A through the real save button, then make a distinct unsaved B.
  await docked.locator("#save-view").click();
  await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().saves === 1);
  await docked.locator("#footer-dirty").filter({ hasText: /^$/ }).waitFor({ state: "attached" });
  scenario.savedA = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot().savedA);
  assert.equal(scenario.savedA.selectedNode, "build");
  await selectAndRead(main, "dockPinned", "write");
  await docked.locator("#kind-filter").selectOption("function");
  await docked.locator("#edge-filter").selectOption("calls");
  const node = docked.locator('.graph-node[data-node-id="write"]');
  const box = await node.boundingBox();
  assert(box, "The test must drag a real rendered node");
  await main.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await main.mouse.down();
  await main.mouse.move(box.x + box.width / 2 + 37, box.y + box.height / 2 + 23, { steps: 3 });
  await main.mouse.up();
  await docked.locator("#zoom-in").click();
  await docked.locator("#graph-viewport").press("ArrowRight");
  await docked.locator("#graph-viewport").press("ArrowDown");
  await docked.locator('[data-legend-edge="candidate"]').click();
  // Use the geometric point on the real relation hit path; the current edge
  // and relation inspector are part of the transient UI, not workspace.view.
  const point = await docked.locator('[data-edge-hit="call"]').evaluate(path => {
    const point = path.getPointAtLength(path.getTotalLength() / 2);
    const at = new DOMPoint(point.x, point.y).matrixTransform(path.getScreenCTM());
    return { x: at.x, y: at.y };
  });
  await main.mouse.click(point.x, point.y);
  const unsavedB = await currentView(main);
  scenario.unsavedB = unsavedB;
  scenario.coordinateTolerance = 0.000001;
  assert.equal(unsavedB.tab, "map");
  assert.equal(unsavedB.selectedNode, "write");
  assert.equal(unsavedB.kind, "function");
  assert.equal(unsavedB.edgeKind, "calls");
  assert(unsavedB.dirty.includes("视图"), "B remains explicitly unsaved");
  assert.equal(unsavedB.relationVisible, true, "Select the relation before migration, not after");
  assert.notEqual(unsavedB.zoom, scenario.savedA.zoom * 100 + "%");

  await docked.locator("#float-window").click();
  await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().mode === "float");
  scenario.floatingView = await unchangedView(main, unsavedB, "float");
  scenario.floating = await measurements(main);
  assert.equal(scenario.floating.logo.width, 24);
  assert.equal(scenario.floating.appDisplay, "flex");
  await main.evaluate(() => window.__ATLAS_DETACHED__.repeatReadyWithSavedView());
  await unchangedView(main, unsavedB, "late same-document state carrying saved A");
  scenario.cycles = [];
  for (let cycle = 1; cycle <= 2; cycle++) {
    const popupPromise = main.waitForEvent("popup");
    await main.frameLocator("#atlas").locator("#open-window").click();
    const popup = await popupPromise;
    await waitStableFrame(popup);
    const preserved = await unchangedView(popup, unsavedB, "window cycle " + cycle);
    const after = await measurements(popup);
    assert.equal(after.logo.width, 24); assert.equal(after.logo.height, 24);
    assert.equal(after.appDisplay, "flex"); assert(after.rules > 0);
    assert.equal(after.projectName, "atlas-ui-fixture");
    await popup.frameLocator("#atlas").locator("body").evaluate(() => {
      window.__ATLAS_MESSAGE_SOURCES__ = [];
      window.addEventListener("message", event => {
        if (event.data?.tag === "openidea-view" && event.data.theme)
          window.__ATLAS_MESSAGE_SOURCES__.push({ parent: event.source === window.parent,
            dark: event.data.theme.dark, origin: event.origin });
      });
    });
    await main.evaluate(() => window.__ATLAS_DETACHED__.sendTheme(true));
    await popup.frameLocator("#atlas").locator("html[data-theme=dark]").waitFor();
    await main.evaluate(() => window.__ATLAS_DETACHED__.sendDirectTheme(false));
    await popup.frameLocator("#atlas").locator("body").evaluate(() => new Promise((resolve, reject) => {
      const done = () => window.__ATLAS_MESSAGE_SOURCES__.some(item => !item.parent && !item.dark);
      if (done()) return resolve();
      const timer = setTimeout(() => {
        window.removeEventListener("message", listener);
        reject(new Error("The opener-origin negative control did not arrive within 5s"));
      }, 5000);
      const listener = () => {
        if (done()) { clearTimeout(timer); window.removeEventListener("message", listener); resolve(); }
      };
      window.addEventListener("message", listener);
    }));
    const sourceAudit = await popup.frameLocator("#atlas").locator("body").evaluate(() => window.__ATLAS_MESSAGE_SOURCES__);
    assert(sourceAudit.some(item => item.parent && item.dark), "Production helper sends from the current parent realm");
    assert(sourceAudit.some(item => !item.parent && !item.dark), "The negative control actually reached the frame");
    assert.equal((await measurements(popup)).theme, "dark", "Opener-origin theme remained rejected");
    await popup.screenshot({ path: screenshotPath.replace(/\.png$/, "-cycle-" + cycle + ".png") });
    const closed = popup.waitForEvent("close");
    await popup.frameLocator("#atlas").locator("#dock-window").click();
    await closed;
    await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().mode === "dockPinned");
    const redockedView = await unchangedView(main, unsavedB, "redock cycle " + cycle);
    const redocked = await measurements(main);
    assert.equal(redocked.logo.width, 24);
    assert.equal(redocked.projectName, "atlas-ui-fixture");
    assert.equal(redocked.theme, "dark", "The same host theme survives docking");
    scenario.cycles.push({ cycle, after, preserved, sourceAudit, redocked, redockedView });
    if (cycle === 1) {
      await main.frameLocator("#atlas").locator("#float-window").click();
      await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().mode === "float");
      await unchangedView(main, unsavedB, "second float");
    }
  }

  // Immediate native/menu move: arm before the last edits, then the host
  // starts the production guard when the real select-node request arrives.
  // Deliberately hold checkpoint ACKs; there is no debounce sleep or manual
  // checkpoint flush between editing C and requesting the move.
  const beforeNative = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
  await main.evaluate(() => window.__ATLAS_DETACHED__.armNativeMove("window"));
  await main.frameLocator("#atlas").locator("body").evaluate(() => {
    document.getElementById("zoom-in").click();
    document.getElementById("graph-viewport").dispatchEvent(new KeyboardEvent("keydown",
      { key: "ArrowLeft", bubbles: true }));
    document.querySelector('.node-item[data-node-id="build"] .node-select').click();
  });
  await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().heldCheckpointReplies > 0);
  const blocked = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
  assert.equal(blocked.mode, "dockPinned", "Native move waits for ACK while retaining the current mode");
  assert.equal(blocked.loads.length, beforeNative.loads.length, "No iframe reload before checkpoint ACK");
  assert.equal(blocked.moves.at(-1).reason, "native-menu-immediate");
  assert.equal(blocked.moves.at(-1).confirmedAt, undefined);
  const unsavedC = await currentView(main);
  assert.equal(unsavedC.selectedNode, "build");
  assert.notEqual(unsavedC.transform, unsavedB.transform);
  const nativePopupPromise = main.waitForEvent("popup");
  await main.evaluate(() => window.__ATLAS_DETACHED__.releaseCheckpoints());
  const nativePopup = await nativePopupPromise;
  await waitStableFrame(nativePopup);
  const nativeRestored = await unchangedView(nativePopup, unsavedC, "immediate native-menu move");
  await nativePopup.frameLocator("#atlas").locator("#source-code").filter({ hasText: "detached-roundtrip-window" }).waitFor();
  const nativeClosed = nativePopup.waitForEvent("close");
  await nativePopup.frameLocator("#atlas").locator("#dock-window").click();
  await nativeClosed;
  await unchangedView(main, unsavedC, "redock after native menu");
  scenario.nativeMenu = { heldBeforeAck: { mode: blocked.mode, loads: blocked.loads.length,
    checkpointReplies: blocked.heldCheckpointReplies }, unsavedC, restored: nativeRestored };
  scenario.after = scenario.cycles[0].after;
  scenario.state = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
  assert.equal(scenario.state.sandbox, "allow-scripts");
  assert.deepEqual(scenario.state.workspaceView, scenario.savedA, "B and C never overwrite saved A");
  assert.equal(scenario.state.revision, scenario.state.savedRevision);
  assert.equal(scenario.state.saves, 1, "Only the explicit A save may write persistent view");
  assert(scenario.state.handled.some(item => item.owner === "popup" && item.request.type === "ready"));
  for (const mode of ["float", "window", "dockPinned"]) {
    assert(scenario.state.handled.some(item => item.mode === mode && item.request.type === "runtime-view-checkpoint" &&
      item.request.payload.projectId === "ui-test-project" &&
      item.request.payload.expectedSnapshotId === "snapshot-test-1"), "Project-bound checkpoint works in " + mode);
    assert(scenario.state.handled.some(item => item.request.type === "set-window-mode" &&
      item.request.payload.mode === mode && item.request.payload.view &&
      item.request.payload.projectId === "ui-test-project"), "Atlas mode request captures its view atomically");
  }
  assert.equal(scenario.assetRequests.filter(item => item.afterDetach && item.resource).length, 0);
  assert.equal(scenario.failedRequests.length, 0);
  assert.equal(scenario.errors.length, 0);
  assert.equal(scenario.state.rejected.length, 0);
  assert.equal(scenario.state.moveErrors.length, 0);
  scenario.assertions.push(
    "Saved A remains unchanged while unsaved B preserves node, relation, filters, layout, zoom/pan and dirty state across two complete mode cycles.",
    "The first assertion after every iframe reload compares the existing view without selecting a node or reopening the map.",
    "Immediate native-menu simulation waits for an intentionally held backend checkpoint ACK and restores the last edit C.",
    "A later state carrying saved A cannot overwrite the current document's B view.",
    "Production receiver/popup sender preserve project and snapshot binding; strict e.source parent validation remains intact.",
    "24px styling and host theme remain consistent; injected CSS/ESM failures generate no subresource request in the candidate."
  );
}
async function verifyDraftProtection(context, entry, scenario) {
  scenario.draftProtection = [];
  for (const kind of ["settings", "note"]) {
    const page = await context.newPage();
    try {
      await setupHost(page, entry, true);
      await waitStableFrame(page);
      const frame = page.frameLocator("#atlas");
      await frame.locator("#project-name").filter({ hasText: "atlas-ui-fixture" }).waitFor();
      let field;
      const marker = "synthetic-unsaved-" + kind + "-must-stay-in-document";
      if (kind === "settings") {
        await frame.locator("#settings-open").click();
        await frame.locator("#config-mode").selectOption("compatible-api");
        field = frame.locator("#config-secret-value");
        await field.fill(marker);
      } else {
        await selectAndRead(page, "dockPinned", "build");
        await frame.locator('[data-inspector="notes"]').click();
        field = frame.locator("#note-body");
        await field.fill(marker);
      }
      const before = await page.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
      const result = await page.evaluate(() => window.__ATLAS_DETACHED__.requestNative("window"));
      assert.equal(result.ok, false, kind + " draft must veto native movement");
      assert(result.error.includes(kind === "settings" ? "设置" : "笔记"), "Veto explains which draft needs saving");
      const after = await page.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
      assert.equal(after.mode, before.mode);
      assert.equal(after.loads.length, before.loads.length, "Veto leaves the original iframe document alive");
      assert.equal(await field.inputValue(), marker, "Unsaved content remains in the original field");
      assert(!JSON.stringify(after).includes(marker), "Sensitive/draft text never enters the runtime checkpoint or requests");
      scenario.draftProtection.push({ kind, blocked: true, sameDocument: true, inputPreserved: true,
        contentAbsentFromCheckpoint: true, message: result.error });
    } finally { await page.close(); }
  }
}
async function runScenario(name, entry, expectStyled, fixedHostBridge = false) {
  const scenario = { name, entry, fixedHostBridge, injectionEnabled: false, errors: [], consoleErrors: [],
    failedRequests: [], assetRequests: [], assertions: [] };
  scenario.entrySha256 = createHash("sha256").update(await readFile(resolve(assetRoot, entry))).digest("hex");
  report.scenarios.push(scenario);
  const context = await browser.newContext({ viewport: { width: 1280, height: 850 } });
  let abortResources = false;
  const registerPage = page => {
    page.on("pageerror", error => scenario.errors.push({ url: page.url(), message: error.message }));
    page.on("console", message => {
      if (message.type() === "error") scenario.consoleErrors.push({ url: page.url(), message: message.text() });
    });
    page.on("requestfailed", request => scenario.failedRequests.push({
      url: request.url(), error: request.failure()?.errorText, injected: abortResources && request.url().startsWith(assetOrigin)
    }));
  };
  context.on("page", registerPage);
  await context.route("**/*", async route => {
    const request = route.request(), url = new URL(request.url());
    if (url.origin !== hostOrigin && url.origin !== assetOrigin) return route.abort("blockedbyclient");
    if (url.origin === assetOrigin) {
      const resource = /\.(?:css|js)$/.test(url.pathname);
      scenario.assetRequests.push({ url: url.href, afterDetach: abortResources, resource });
      if (abortResources && resource) return route.abort("connectionrefused");
    }
    return route.continue();
  });
  try {
    const main = await context.newPage();
    console.log(name + ": opening docked Atlas");
    await setupHost(main, entry, fixedHostBridge);
    await main.frameLocator("#atlas").locator("#project-name").filter({ hasText: "atlas-ui-fixture" }).waitFor();
    await waitStableFrame(main);
    scenario.before = await measurements(main);
    assert.equal(scenario.before.logo.width, 24);
    assert.equal(scenario.before.logo.height, 24);
    assert.equal(scenario.before.appDisplay, "flex");
    assert(scenario.before.bridgePresent, "Use the real frozen host bridge");
    await main.frameLocator("#atlas").locator('[data-tab="map"]').click();
    await main.frameLocator("#atlas").locator('.node-item[data-node-id="build"] .node-select').click();
    await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().handled.some(item => item.request.type === "select-node"));
    scenario.mainState = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
    assert(scenario.mainState.handled.some(item => item.request.type === "select-node" &&
      item.request.payload.projectId === "ui-test-project" && item.request.payload.expectedSnapshotId === "snapshot-test-1"));
    scenario.assertions.push("Docked assets, real bridge, ready state and project-bound select-node work.");

    abortResources = true;
    scenario.injectionEnabled = true;
    if (fixedHostBridge) {
      await verifyFixedHost(main, scenario, resolve(dirname(reportPath), name + ".png"));
      await verifyDraftProtection(context, entry, scenario);
      scenario.status = "passed";
      return;
    }
    const popupPromise = main.waitForEvent("popup");
    await main.evaluate(() => window.__ATLAS_DETACHED__.detach());
    const popup = await popupPromise;
    console.log(name + ": moved the iframe into the popup");
    await waitStableFrame(popup);
    scenario.after = await measurements(popup);
    // A diagnostic uses the real bridge from the frame; it cannot reach the
    // host through any helper outside the production message contract.
    await popup.frameLocator("#atlas").locator("body").evaluate(() => window.openidea.postMessage(JSON.stringify({
      requestId: "detached-readonly-probe", type: "select-node",
      payload: { nodeId: "build", projectId: "ui-test-project", expectedSnapshotId: "snapshot-test-1" }
    })));
    await main.waitForFunction(() => window.__ATLAS_DETACHED__.snapshot().observed.some(item =>
      item.owner === "popup" && item.request?.requestId === "detached-readonly-probe"));
    await main.evaluate(() => window.__ATLAS_DETACHED__.sendTheme(true));
    // Two animation frames settle any already queued theme delivery; no blind sleep.
    await popup.frameLocator("#atlas").locator("body").evaluate(() => new Promise(resolve =>
      requestAnimationFrame(() => requestAnimationFrame(resolve))));
    scenario.afterTheme = await measurements(popup);
    scenario.state = await main.evaluate(() => window.__ATLAS_DETACHED__.snapshot());
    assert.equal(scenario.state.sandbox, "allow-scripts");
    assert(scenario.state.loads.some(load => load.owner === "main") &&
      scenario.state.loads.some(load => load.owner === "popup"), "DOM adoption reloads the actual iframe");
    assert(!scenario.state.handled.some(item => item.request.requestId === "detached-readonly-probe"),
      "An opener-only listener misses the frame's popup-parent request");
    assert.notEqual(scenario.afterTheme.theme, "dark", "The real bridge rejects a reply sent from the opener");
    if (expectStyled) {
      assert.equal(scenario.after.logo.width, 24);
      assert.equal(scenario.after.logo.height, 24);
      assert.equal(scenario.after.appDisplay, "flex");
      assert(scenario.state.observed.some(item => item.owner === "popup" && item.request?.type === "ready"),
        "The inlined app starts, but sends ready to the popup");
      assert.equal(scenario.assetRequests.filter(item => item.afterDetach && item.resource).length, 0,
        "Self-contained page makes no CSS/ESM subresource requests after detachment");
      assert.equal(scenario.errors.length, 0);
      scenario.assertions.push("Inline resources keep the 24px logo and flex layout under injected subresource failure.",
        "Real app ready and read-only requests reach the popup, and the unfixed host does not handle them.",
        "Theme reply from the opener is rejected by the real frame bridge's parent-source check.");
    } else {
      assert(scenario.after.logo.width > 100 && scenario.after.logo.height > 100, "Lost styles reproduce the oversized logo");
      assert.equal(scenario.after.appDisplay, "block");
      assert(scenario.failedRequests.some(item => /\.css$/.test(item.url)) &&
        scenario.failedRequests.some(item => /\.js$/.test(item.url)), "Both CSS and entry ESM failures were actually injected");
      assert(!scenario.state.observed.some(item => item.owner === "popup" && item.request?.type === "ready"),
        "The app module cannot send ready after its request failed");
      scenario.assertions.push("Injected CSS/ESM failures reproduce the oversized logo and prevent application startup.",
        "The iframe itself reloads successfully and retains its real sandboxed bridge.",
        "Popup-parent requests and opener-origin replies also demonstrate the separate host transport defect.");
    }
    await popup.screenshot({ path: resolve(dirname(reportPath), name + ".png") });
    scenario.status = "passed";
  } catch (error) {
    scenario.status = "failed"; scenario.failure = String(error?.stack || error); throw error;
  } finally { await context.close(); }
}

try {
  await mkdir(dirname(reportPath), { recursive: true });
  await runScenario("external-resources-unfixed-host", process.env.ATLAS_UI_BASELINE_ENTRY || "index.html", false);
  if (phase !== "baseline") await runScenario("inline-resources-unfixed-host", process.env.ATLAS_UI_CANDIDATE_ENTRY || "atlas.html", true);
  if (phase === "all") await runScenario("inline-resources-production-host-fix",
    process.env.ATLAS_UI_CANDIDATE_ENTRY || "atlas.html", true, true);
  report.status = phase === "all" ? "passed" : phase === "baseline" ? "baseline-reproduced" : "resources-verified-host-fix-pending";
} catch (error) {
  failure = error; report.status = "failed"; report.failure = String(error?.stack || error);
} finally {
  await browser.close();
  assetServer.stop(true); hostServer.stop(true);
  await mkdir(dirname(reportPath), { recursive: true });
  await writeFile(reportPath, JSON.stringify(report, null, 2) + "\n");
  console.log(JSON.stringify({ status: report.status, reportPath, scenarios: report.scenarios.map(s => ({
    name: s.name, status: s.status, before: s.before, after: s.after, assertions: s.assertions, failure: s.failure
  })) }, null, 2));
}
if (failure) throw failure;
