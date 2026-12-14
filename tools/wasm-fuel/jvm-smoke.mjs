// Execute the production component against a generated, isolated 42-file JVM project.
// Usage: node tools/wasm-fuel/jvm-smoke.mjs --harness <atlas-fuel-repro executable> --wasm dist/plugin.wasm
import fs from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
function argument(name) {
  const index = process.argv.indexOf(name);
  if (index < 0 || !process.argv[index + 1]) throw new Error("Required argument: " + name);
  return path.resolve(process.argv[index + 1]);
}
const harness = argument("--harness");
const wasm = argument("--wasm");
const digest = value => createHash("sha256").update(value).digest("hex");
for (const required of [harness, wasm]) assert(fs.statSync(required).isFile(), required);
const artifacts = path.join(repo, "dist", "fuel-repro");
for (let current = artifacts; ; current = path.dirname(current)) {
  if (fs.existsSync(current)) assert(!fs.lstatSync(current).isSymbolicLink(), "Refusing linked artifact path");
  if (path.dirname(current) === current) break;
}
fs.mkdirSync(artifacts, { recursive: true });
const run = fs.mkdtempSync(path.join(artifacts, "jvm-smoke-"));
const fixture = path.join(run, "fixture");
const output = path.join(run, "messages");
const files = new Map([
  ["pom.xml", "<project><modelVersion>4.0.0</modelVersion><groupId>demo</groupId><artifactId>mixed</artifactId><version>1.0.0</version></project>"],
  ["src/main/java/demo/JavaApi.java", "package demo; public class JavaApi { public int value(){ return 1; } }"],
  ["src/main/kotlin/demo/KotlinApi.kt", "package demo\nclass KotlinApi { fun value(): Int { return 2 } }"],
  ["src/main/groovy/demo/GroovyApi.groovy", "package demo\nclass GroovyApi { int value() { return 3 } }"],
  ["src/main/java/demo/JavaClient.java", "package demo; class JavaClient { int fromKotlin(KotlinApi api){ return api.value(); } int fromGroovy(GroovyApi api){ return api.value(); } }"],
  ["src/main/kotlin/demo/KotlinClient.kt", "package demo\nclass KotlinClient { fun fromJava(api: JavaApi): Int { return api.value() }\nfun fromGroovy(api: GroovyApi): Int { return api.value() } }"],
  ["src/main/groovy/demo/GroovyClient.groovy", "package demo\nclass GroovyClient { int fromJava(JavaApi api) { return api.value() }\nint fromKotlin(KotlinApi api) { return api.value() } }"],
]);
for (let index = 0; index < 12; index++) {
  const name = "Item" + String(index).padStart(2, "0");
  files.set("src/main/java/demo/" + name + ".java", "package demo; class " + name + " { int value() { return 1; } }");
  files.set("src/main/kotlin/demo/" + name + ".kt", "package demo\nclass K" + name + " { fun value(): Int { return 2 } }");
  files.set("src/main/groovy/demo/" + name + ".groovy", "package demo\nclass G" + name + " { int value() { return 3 } }");
}
const inventory = [];
for (const [relative, text] of files) {
  const target = path.join(fixture, relative);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, text);
  inventory.push({ path: relative, bytes: Buffer.byteLength(text), sha256: digest(text) });
}
const logicalRoot = fixture.replaceAll("\\", "/");
const projectId = "project-" + digest(logicalRoot);
fs.writeFileSync(path.join(run, "fixture.json"), JSON.stringify(inventory, null, 2));
const logPath = path.join(run, "run.log");
const log = fs.openSync(logPath, "w");
console.log("JVM fixture: 42 source files; evidence directory: " + run);
const started = Date.now();
const processResult = spawnSync(harness, [wasm, fixture, output, logicalRoot, "full", projectId],
  { stdio: ["ignore", log, log], timeout: 300_000, windowsHide: true });
fs.closeSync(log);
const envelopes = [];
const chunks = new Map();
if (fs.existsSync(output)) {
  for (const name of fs.readdirSync(output).filter(name => /^message-.*\.json$/.test(name)).sort()) {
    const message = JSON.parse(fs.readFileSync(path.join(output, name), "utf8"));
    const data = message.data ?? {};
    if (data.transferId && typeof data.chunk === "string") {
      const parts = chunks.get(data.transferId) ?? new Map();
      parts.set(data.index, data.chunk);
      chunks.set(data.transferId, parts);
      if (parts.size === data.total) {
        envelopes.push(JSON.parse(Array.from({ length: data.total }, (_, index) => parts.get(index)).join("")));
      }
    } else envelopes.push(message);
  }
}
const states = envelopes.filter(message => message.data?.analysisTask).map(message => message.data);
const state = states.at(-1) ?? {};
const text = fs.readFileSync(logPath, "utf8");
const summary = /RUN_SUMMARY peak_segment_fuel=(\d+) peak_linear_memory_bytes=(\d+) memory_growths=(\d+) calls=(\d+)/.exec(text);
const evidence = {
  wasmSha256: digest(fs.readFileSync(wasm)),
  harnessSha256: digest(fs.readFileSync(harness)),
  expectedTargets: 42, sourceCount: 42, inputCount: files.size,
  processExitCode: processResult.status, elapsedMs: Date.now() - started,
  error: processResult.error?.message ?? null,
  peakSegmentFuel: summary ? Number(summary[1]) : null,
  peakLinearMemoryBytes: summary ? Number(summary[2]) : null,
  calls: summary ? Number(summary[4]) : null,
  task: state.analysisTask ?? null, archive: state.analysisArchive ?? null,
  logPath,
};
fs.writeFileSync(path.join(run, "evidence.json"), JSON.stringify(evidence, null, 2));
assert.equal(processResult.status, 0, "Harness failed; inspect " + logPath);
assert.equal(state.analysisTask?.status, "completed", "Task must complete all targets");
assert.equal(state.analysisTask?.result?.completed, 42);
assert.equal(state.analysisTask?.result?.total, 42);
assert.equal(state.analysisArchive?.completed, 42);
assert.equal(state.analysisArchive?.hasErrors, false);
assert(summary, "Missing runtime budget measurements");
assert(evidence.peakSegmentFuel <= 60_000_000_000);
assert(evidence.peakLinearMemoryBytes <= 256 * 1024 * 1024);
console.log(JSON.stringify({
  passed: true, evidence: path.join(run, "evidence.json"), completed: 42,
  peakSegmentFuel: evidence.peakSegmentFuel, peakLinearMemoryBytes: evidence.peakLinearMemoryBytes,
  calls: evidence.calls, wasmSha256: evidence.wasmSha256,
}, null, 2));
