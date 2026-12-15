// Validate a staged component and exercise each new grammar in the isolated host.
import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const argument = name => {
  const index = process.argv.indexOf(name);
  assert(index >= 0 && process.argv[index + 1], 'Required argument: ' + name);
  return path.resolve(process.argv[index + 1]);
};
const cli = argument('--cli');
const harness = argument('--harness');
const wasm = argument('--wasm');
const digest = value => createHash('sha256').update(value).digest('hex');
for (const required of [cli, harness, wasm]) assert(fs.statSync(required).isFile(), required);
const artifacts = path.join(repo, 'dist', 'fuel-repro');
for (let current = artifacts; ; current = path.dirname(current)) {
  if (fs.existsSync(current)) assert(!fs.lstatSync(current).isSymbolicLink(), 'Refusing linked artifact path');
  if (path.dirname(current) === current) break;
}
fs.mkdirSync(artifacts, { recursive: true });
const run = fs.mkdtempSync(path.join(artifacts, 'polyglot-smoke-'));
const staged = path.join(run, 'component-check');
// Stage every declared MCP schema so newly registered tools are exercised by
// the same manifest check. This repository uses quoted relative file paths.
const manifestFile = path.join(repo, 'plugin.toml');
assert(fs.statSync(manifestFile).size <= 1024 * 1024, 'Manifest exceeds staging budget');
const manifest = fs.readFileSync(manifestFile, 'utf8');
const assignments = [...manifest.matchAll(/^\s*inputSchema\s*=/gm)];
const schemas = [...manifest.matchAll(/^\s*inputSchema\s*=\s*"([^"\r\n]+)"\s*(?:#[^\r\n]*)?$/gm)].map(match => match[1]);
assert(schemas.length === assignments.length && schemas.length <= 128, 'Unsupported MCP schema declarations');
const canonicalRepo = fs.realpathSync(repo);
for (const relative of schemas) {
  assert(relative.length <= 4096 && /^[A-Za-z0-9_./-]+\.json$/.test(relative), 'Invalid schema path: ' + relative);
  assert(!path.isAbsolute(relative) && relative.split('/').every(part => part && part !== '.' && part !== '..'),
    'Schema must remain inside the staged project');
  const source = path.join(repo, relative);
  const canonicalRelative = path.relative(canonicalRepo, fs.realpathSync(source));
  assert(canonicalRelative && !canonicalRelative.startsWith('..' + path.sep) && canonicalRelative !== '..'
    && !path.isAbsolute(canonicalRelative), 'Schema symlink leaves the source project');
  const stat = fs.statSync(source);
  assert(stat.isFile() && stat.size <= 256 * 1024, 'Schema exceeds staging budget');
  JSON.parse(fs.readFileSync(source, 'utf8'));
}
for (const relative of new Set(['plugin.toml', 'docs/plugin-overview.md', 'CHANGELOG.md',
  'web/icon.svg', 'web/toolwindow-icon.svg', 'web/atlas.html', ...schemas])) {
  const target = path.join(staged, relative);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.copyFileSync(path.join(repo, relative), target);
}
const testedWasm = path.join(staged, 'dist', 'plugin.wasm');
fs.mkdirSync(path.dirname(testedWasm), { recursive: true });
fs.copyFileSync(wasm, testedWasm);
const fixture = path.join(run, 'fixture');
const output = path.join(run, 'messages');
const files = new Map([
  ['python/main.py', 'def step():\n    return 1\n\ndef run():\n    return step()\n'],
  ['go/main.go', 'package demo\nfunc step() int { return 1 }\nfunc run() int { return step() }\n'],
  ['php/main.php', '<?php function step(){return 1;} function run(){return step();}'],
  ['csharp/Main.cs', 'class Demo { static int Step(){return 1;} int Run(){return Step();} }'],
  ['c/main.c', 'int c_step(void){return 1;} int c_run(void){return c_step();}'],
  ['cpp/main.cpp', 'namespace demo { int cxx_step(){return 1;} int cxx_run(){return cxx_step();} }'],
  ['objc/Main.m', '@interface Demo\n- (void)step;\n- (void)run;\n@end\n@implementation Demo\n- (void)step {}\n- (void)run { [self step]; }\n@end\n'],
  ['dart/main.dart', 'void step() {} void run() { step(); }'],
  ['swift/Main.swift', 'func step() {}\nfunc run() { step() }\n'],
  ['elixir/main.ex', 'defmodule Demo do\n  def step(), do: :ok\n  def run(), do: step()\nend\n'],
  ['haskell/Main.hs', 'module Main where\nstep :: Int -> Int\nstep x = x\nrun = step 1\n'],
  ['scala/Main.scala', 'object Demo { def step(): Unit = {}; def run(): Unit = { step() } }'],
  ['ruby/main.rb', 'class Demo\n  def step\n    1\n  end\n  def run\n    step\n  end\nend\n'],
  ['odin/main.odin', 'package demo\nstep :: proc() {}\nrun :: proc() { step() }\n'],
  ['zig/main.zig', 'pub fn step() void {}\npub fn run() void { step(); }\n'],
]);
const inventory = [];
for (const [relative, text] of files) {
  const target = path.join(fixture, relative);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, text);
  inventory.push({ path: relative, bytes: Buffer.byteLength(text), sha256: digest(text) });
}
fs.writeFileSync(path.join(run, 'fixture.json'), JSON.stringify(inventory, null, 2));
const logProcess = (executable, args, filename) => {
  const log = fs.openSync(path.join(run, filename), 'w');
  const start = Date.now();
  const result = spawnSync(executable, args, { stdio: ['ignore', log, log], timeout: 300_000, windowsHide: true });
  fs.closeSync(log);
  return { exitCode: result.status, error: result.error?.message ?? null, elapsedMs: Date.now() - start };
};
console.log('Staged package validation and 15-source isolated Wasm smoke: ' + run);
const checked = logProcess(cli, ['check', staged], 'component-check.log');
const logicalRoot = fixture.replaceAll('\\', '/');
const projectId = 'project-' + digest(logicalRoot);
const execution = checked.exitCode === 0
  ? logProcess(harness, [testedWasm, fixture, output, logicalRoot, 'full', projectId], 'run.log')
  : { exitCode: null, error: 'Component check failed', elapsedMs: 0 };
const envelopes = [], chunks = new Map();
if (fs.existsSync(output)) for (const filename of fs.readdirSync(output).filter(name => /^message-.*\.json$/.test(name)).sort()) {
  const message = JSON.parse(fs.readFileSync(path.join(output, filename), 'utf8'));
  const data = message.data ?? {};
  if (data.transferId && typeof data.chunk === 'string') {
    const parts = chunks.get(data.transferId) ?? new Map();
    parts.set(data.index, data.chunk);
    chunks.set(data.transferId, parts);
    if (parts.size === data.total) envelopes.push(JSON.parse(Array.from({ length: data.total }, (_, index) => parts.get(index)).join('')));
  } else envelopes.push(message);
}
const state = envelopes.filter(message => message.data?.analysisTask).at(-1)?.data ?? {};
const log = fs.existsSync(path.join(run, 'run.log')) ? fs.readFileSync(path.join(run, 'run.log'), 'utf8') : '';
const summary = /RUN_SUMMARY peak_segment_fuel=(\d+) peak_linear_memory_bytes=(\d+) memory_growths=(\d+) calls=(\d+)/.exec(log);
const evidence = {
  wasmSha256: digest(fs.readFileSync(testedWasm)), wasmBytes: fs.statSync(testedWasm).size,
  harnessSha256: digest(fs.readFileSync(harness)), expectedTargets: files.size,
  fixtureBytes: inventory.reduce((sum, item) => sum + item.bytes, 0),
  checked, execution,
  compileMs: Number(/COMPILED elapsed_ms=(\d+)/.exec(log)?.[1] ?? NaN),
  peakSegmentFuel: summary ? Number(summary[1]) : null,
  peakLinearMemoryBytes: summary ? Number(summary[2]) : null,
  calls: summary ? Number(summary[4]) : null,
  task: state.analysisTask ?? null, archive: state.analysisArchive ?? null,
  runtimeLimits: { normalFuel: 5_000_000_000, backgroundFuel: 60_000_000_000, normalSeconds: 5, backgroundSeconds: 60, linearMemoryBytes: 256 * 1024 * 1024 },
  limitation: 'Isolated Wasmtime host with fixed fixture and mocked IDE APIs; no live UI or model/provider execution.',
};
fs.writeFileSync(path.join(run, 'evidence.json'), JSON.stringify(evidence, null, 2));
assert.equal(checked.exitCode, 0, 'Component check failed: ' + path.join(run, 'component-check.log'));
assert.equal(execution.exitCode, 0, 'Wasm execution failed: ' + path.join(run, 'run.log'));
assert.equal(state.analysisTask?.status, 'completed', 'All source targets must complete');
assert.equal(state.analysisTask?.result?.completed, files.size);
assert.equal(state.analysisTask?.result?.total, files.size);
assert.equal(state.analysisArchive?.completed, files.size);
assert.equal(state.analysisArchive?.hasErrors, false);
assert(summary, 'Missing runtime measurements');
assert(evidence.peakSegmentFuel <= 60_000_000_000);
assert(evidence.peakLinearMemoryBytes <= 256 * 1024 * 1024);
console.log(JSON.stringify({ passed: true, evidence: path.join(run, 'evidence.json'),
  completed: files.size, ...evidence }, null, 2));
