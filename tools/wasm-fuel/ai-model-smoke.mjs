// Real Wasm + disk persistence + a bounded loopback HTTP server. No user keychain.
import fs from "node:fs";
import path from "node:path";
import http from "node:http";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const arg = name => { const i = process.argv.indexOf(name); assert(i >= 0 && process.argv[i + 1], "Missing " + name); return process.argv[i + 1]; };
const harness = path.resolve(arg("--harness")), wasm = path.resolve(arg("--wasm"));
const protocol = process.argv.includes("--protocol") ? arg("--protocol") : "chat";
assert(["chat", "responses"].includes(protocol));
const expectFailure = process.argv.includes("--expect-failure");
const digest = value => createHash("sha256").update(value).digest("hex");
for (const p of [harness, wasm]) assert(fs.statSync(p).isFile(), p);
const artifactRoot = path.join(repo, "dist", "fuel-repro");
fs.mkdirSync(artifactRoot, { recursive: true });
for (let p = artifactRoot; ; p = path.dirname(p)) {
  assert(!fs.lstatSync(p).isSymbolicLink(), "Refusing linked output");
  if (path.dirname(p) === p) break;
}
const run = fs.mkdtempSync(path.join(artifactRoot, expectFailure ? "ai-model-baseline-" : "ai-model-smoke-"));
const testedWasm = path.join(run, "plugin.wasm");
fs.copyFileSync(wasm, testedWasm);
const requests = [], serverErrors = [];
const delayMs = 6_000;
const route = protocol === "responses" ? "/v1/responses" : "/v1/chat/completions";
const server = http.createServer((request, response) => {
  let size = 0; const parts = [];
  request.on("data", bytes => { size += bytes.length; if (size > 128 * 1024) request.destroy(); else parts.push(bytes); });
  request.on("end", () => {
    try {
      assert.equal(request.method, "POST"); assert.equal(request.url, route);
      assert.equal(request.headers.authorization, "Bearer atlas-fixture-only");
      const body = JSON.parse(Buffer.concat(parts).toString("utf8"));
      assert.equal(body.model, "fixture-model"); assert.equal(body.stream, true);
      const prompt = protocol === "chat" ? body.messages.find(item => item.role === "user")?.content : body.input[0].content[0].text;
      const context = JSON.parse(prompt.slice(prompt.indexOf("\n\n") + 2));
      assert(context.sources?.length > 0); assert(context.requestId && context.projectId);
      const result = JSON.stringify({ title: "Isolated component result", markdown: "## SYNTHETIC LOOPBACK FIXTURE\nThe supplied file contains the fixture function.", citations: context.sources.map(source => source.citation) });
      const halves = [result.slice(0, Math.floor(result.length / 2)), result.slice(Math.floor(result.length / 2))];
      const events = protocol === "chat"
        ? halves.map(content => "data: " + JSON.stringify({ choices: [{ delta: { content }, finish_reason: null }] }) + "\n\n").concat(
          "data: " + JSON.stringify({ choices: [{ delta: {}, finish_reason: "stop" }] }) + "\n\n", "data: [DONE]\n\n")
        : halves.map(delta => "event: response.output_text.delta\ndata: " + JSON.stringify({ type: "response.output_text.delta", output_index: 0, content_index: 0, delta }) + "\n\n").concat(
          "event: response.completed\ndata: " + JSON.stringify({ type: "response.completed", response: { status: "completed", output: [{ type: "message", role: "assistant", status: "completed", content: [{ type: "output_text", text: result }] }] } }) + "\n\n");
      const wire = events.join("");
      requests.push({ protocol, projectId: context.projectId, requestId: context.requestId, sources: context.sources.length, model: body.model, delayMs, authorizationWasSynthetic: true });
      setTimeout(() => {
        if (response.destroyed) return;
        response.writeHead(200, { "Content-Type": "text/event-stream", "Content-Length": Buffer.byteLength(wire), "Connection": "close" });
        response.write(events[0]);
        setTimeout(() => { if (!response.destroyed) response.end(events.slice(1).join("")); }, 100);
      }, delayMs);
    } catch (error) {
      serverErrors.push(error.message);
      response.writeHead(400, { "Connection": "close" }); response.end("Invalid synthetic fixture request");
    }
  });
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const endpoint = "http://127.0.0.1:" + server.address().port + route;
const fixtures = ["project-a", "project-b"].map(name => path.join(run, name));
for (const fixture of fixtures) {
  fs.mkdirSync(path.join(fixture, "src"), { recursive: true });
  fs.writeFileSync(path.join(fixture, "src", "main.py"), "def fixture_step():\n    return 1\n\ndef fixture_run():\n    return fixture_step()\n");
}
const steps = [];
const archiveHashes = root => {
  const values = {};
  const visit = dir => {
    for (const name of fs.readdirSync(dir).sort()) {
      const p = path.join(dir, name), info = fs.lstatSync(p);
      assert(!info.isSymbolicLink(), "Refusing linked result");
      if (info.isDirectory()) visit(p);
      else { assert(info.isFile()); values[path.relative(root, p)] = digest(fs.readFileSync(p)); }
    }
  };
  visit(root); return values;
};
const runStep = async (name, mode, fixture) => {
  const output = path.join(run, name), logical = fixture.replaceAll("\\", "/");
  const projectId = "project-" + digest(logical);
  const log = fs.openSync(path.join(run, name + ".log"), "w");
  const started = Date.now();
  const child = spawn(harness, [testedWasm, fixture, output, logical, mode, projectId, endpoint], { stdio: ["ignore", log, log], windowsHide: true });
  const result = await new Promise(resolve => {
    const timer = setTimeout(() => { child.kill(); resolve({ exitCode: null, error: "120 second harness bound" }); }, 120_000);
    child.once("error", error => { clearTimeout(timer); resolve({ exitCode: null, error: error.message }); });
    child.once("exit", code => { clearTimeout(timer); resolve({ exitCode: code, error: null }); });
  });
  fs.closeSync(log);
  const read = filename => fs.existsSync(path.join(output, filename)) ? JSON.parse(fs.readFileSync(path.join(output, filename), "utf8")) : null;
  const step = { name, mode, projectId, ...result, elapsedMs: Date.now() - started, runtime: read("ai-model-runtime.json"), result: read("ai-model-result.json") };
  steps.push(step); console.log(JSON.stringify({ name, exitCode: step.exitCode, elapsedMs: step.elapsedMs, runtime: step.runtime }));
  return step;
};
let pass = false, failure = null;
try {
  console.log("Isolated model component smoke: " + run);
  for (const [name, mode] of [["save-without-project", "ai-model-save"], ["reload-without-project", "ai-model-read"]]) {
    const step = await runStep(name, mode, fixtures[0]);
    assert.equal(step.exitCode, 0, name + " failed");
    assert.equal(step.result.globalConfigConfirmed, true);
    assert.equal(step.result.projectAvailable, false);
    assert(!fs.existsSync(path.join(fixtures[0], ".atlas")), "Global model action wrote project files");
    assert.equal(step.runtime.httpRequests, 0, "Settings must not invoke models");
  }
  const first = await runStep("project-a-analysis", "ai-model-run", fixtures[0]);
  if (expectFailure) {
    assert.notEqual(first.exitCode, 0, "Old component unexpectedly passed slow headers");
    assert.equal(first.runtime.httpRequests, 1);
    assert.equal(requests.length, 1, "The loopback server must have received the request");
    assert(first.runtime.availableCallBudgetMs > 0 && first.runtime.availableCallBudgetMs <= 5_000 &&
      first.runtime.availableCallBudgetMs < delayMs, "Expected the ordinary five-second connection budget");
    assert.equal(first.runtime.responseHeadersMs, 0, "Old invocation must time out before headers");
    assert.equal(first.result, null, "A failed baseline must not contain a completed result");
    const log = fs.readFileSync(path.join(run, "project-a-analysis.log"), "utf8");
    const timeoutLine = log.split(/\r?\n/).find(line =>
      /isolated host wall-clock deadline exceeded|timed out|fixture header timeout/i.test(line));
    assert(timeoutLine, "Baseline failure must explicitly identify a timeout, not an unrelated error");
    first.expectedTimeoutEvidence = timeoutLine.trim();
  } else {
    assert.equal(first.exitCode, 0, "First project analysis failed");
    const firstArchive = archiveHashes(path.join(fixtures[0], ".atlas"));
    const second = await runStep("project-b-analysis", "ai-model-run", fixtures[1]);
    assert.deepEqual(archiveHashes(path.join(fixtures[0], ".atlas")), firstArchive,
      "Working in project B changed project A's analysis files");
    assert.equal(second.exitCode, 0, "Second project global-model reuse failed");
    assert.notEqual(first.projectId, second.projectId);
    for (const step of [first, second]) {
      assert.equal(step.result.persistedResult, true);
      assert.equal(step.runtime.requestTimeoutMs, 30_000);
      assert(step.runtime.availableCallBudgetMs > delayMs && step.runtime.availableCallBudgetMs <= 60_000);
      assert(step.runtime.responseHeadersMs >= 5_500);
      assert(step.runtime.peakSegmentFuel <= 60_000_000_000);
      assert(step.runtime.peakLinearMemoryBytes <= 256 * 1024 * 1024);
      assert.equal(step.runtime.httpRequests, 1);
    }
    assert.equal(requests.length, 2);
    assert.deepEqual(requests.map(item => item.projectId), [first.projectId, second.projectId]);
    assert.notEqual(first.result.completed.data.analysis.id, second.result.completed.data.analysis.id);
    assert.notEqual(requests[0].requestId, requests[1].requestId);
    for (const [index, step] of [first, second].entries()) {
      assert.equal(step.result.newProjectHistoryEmpty, true);
      assert.equal(step.result.completed.data.request.id, requests[index].requestId);
      assert.equal(step.result.completed.data.request.projectId, step.projectId);
      assert.equal(step.result.completed.data.analysis.requestId, requests[index].requestId);
      assert(step.result.completed.data.analysis.anchors.every(anchor => anchor.projectId === step.projectId));
    }
  }
  assert.equal(serverErrors.length, 0);
  const storage = fs.readFileSync(path.join(run, "global-model-fixture.json"), "utf8");
  assert(!storage.includes("fixture-synthetic-key") && !storage.includes("atlas-fixture-only"));
  pass = true;
} catch (error) { failure = error.message; }
finally {
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
}
const evidence = { passed: pass, expectedBaselineFailure: expectFailure, protocol, failure,
  wasmBytes: fs.statSync(testedWasm).size, wasmSha256: digest(fs.readFileSync(testedWasm)),
  harnessSha256: digest(fs.readFileSync(harness)), serverDelayMs: delayMs, steps, requests, serverErrors,
  limits: { normalSeconds: 5, taskSeconds: 60, normalFuel: 5_000_000_000, taskFuel: 60_000_000_000, memoryBytes: 256 * 1024 * 1024 },
  boundary: "Real Wasm and loopback HTTP with delayed headers and streamed synthetic results; disk-backed isolated host storage and synthetic key presence. Does not test actual IDE keychain, authorization UI or an external model provider." };
fs.writeFileSync(path.join(run, "evidence.json"), JSON.stringify(evidence, null, 2));
console.log(JSON.stringify({ passed: pass, failure, evidence: path.join(run, "evidence.json") }, null, 2));
if (!pass) process.exitCode = 1;
