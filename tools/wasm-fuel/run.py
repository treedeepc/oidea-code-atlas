"""Run the production Atlas Wasm component against a fixed, isolated source fixture."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
import subprocess
import sys
import time
from pathlib import Path

FIXTURE_REVISION = "5530ad00f0acfa9c5aeac47cd664038aeb53f4ac"
FULL_FIXTURE_REVISION = "315adb91c0969ba213610cb1b0a31da649332422"
# Match src/language.rs and the default excluded directories. Only tracked
# analysis inputs are copied; a real project cache, credentials, and outputs are never inputs.
SOURCE_SUFFIXES = {".rs", ".java", ".kt", ".kts", ".groovy", ".gvy", ".gy", ".gsh", ".gradle",
                   ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
                   ".vue", ".html", ".htm", ".css", ".scss", ".sass", ".less", ".styl", ".stylus"}
MANIFEST_NAMES = {"Cargo.toml", "Cargo.lock", "package.json", "tsconfig.json", "jsconfig.json",
                  "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"}
EXCLUDED_DIRS = {".atlas", ".git", "target", "node_modules", ".gradle", "build"}
MAX_FIXTURE_INPUTS = 10_000
SOURCE_NAMES = {"Jenkinsfile"}
NORMAL_FUEL = 5_000_000_000
BACKGROUND_FUEL = 60_000_000_000
MEMORY_BYTES = 256 << 20


def is_source_path(name: str) -> bool:
    path = Path(name)
    return path.name not in MANIFEST_NAMES and (
        path.suffix in SOURCE_SUFFIXES or path.name in SOURCE_NAMES
    )


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()



def assert_no_links(path: Path) -> None:
    absolute = path.absolute()
    for candidate in [*reversed(absolute.parents), absolute]:
        try:
            metadata = candidate.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(metadata.st_mode) or getattr(metadata, "st_file_attributes", 0) & 0x400:
            raise RuntimeError(f"Refusing symlink/reparse path: {candidate}")


def archive_previous_outputs(artifacts: Path, label: str) -> None:
    previous = [artifacts / label]
    previous.extend(
        artifacts / f"{label}{suffix}"
        for suffix in [".log", "-evidence.json", "-fixture.json", "-build.log"]
    )
    for path in previous:
        assert_no_links(path)
    existing = [path for path in previous if path.exists()]
    if not existing:
        return
    history = artifacts / "history" / f"{label}-{time.time_ns()}"
    assert_no_links(history)
    history.mkdir(parents=True)
    for path in existing:
        path.rename(history / path.name)


def prepare_fixture(
    repo: Path, artifacts: Path, revision: str = FIXTURE_REVISION, mode: str = "scope"
) -> tuple[Path, list[dict]]:
    if mode not in {"scope", "full", "ai-scope"}:
        raise ValueError(f"Unknown fixture mode: {mode}")
    assert_no_links(artifacts)
    fixture = artifacts / "fixture-controlled"
    assert_no_links(fixture)
    if fixture.exists():
        retired = artifacts / "retired-fixtures"
        assert_no_links(retired)
        retired.mkdir(exist_ok=True)
        fixture.rename(retired / str(time.time_ns()))
    fixture.mkdir()
    assert_no_links(fixture)
    if fixture.resolve().parent != artifacts.resolve():
        raise RuntimeError("The fixture must be owned by this harness.")
    command = ["git", "ls-tree", "-r", "-z", "--format=%(objectmode)%x09%(path)", revision]
    if mode == "scope":
        command += ["--", "src", "Cargo.toml"]
    entries = subprocess.check_output(command, cwd=repo, text=True).split("\0")
    paths = []
    for entry in filter(None, entries):
        parts = entry.split("\t", 1)
        if len(parts) != 2:
            raise RuntimeError("Git tree entry is missing its object mode.")
        object_mode, name = parts
        if mode in {"full", "ai-scope"} and (
            EXCLUDED_DIRS & set(Path(name).parts[:-1])
            or not (is_source_path(name) or Path(name).name in MANIFEST_NAMES)
        ):
            continue
        if object_mode not in {"100644", "100755"}:
            raise RuntimeError(f"Refusing non-regular tracked input (mode {object_mode}): {name}")
        paths.append(name)
    if mode in {"full", "ai-scope"}:
        source_count = sum(is_source_path(name) for name in paths)
        if revision == FULL_FIXTURE_REVISION and (len(paths) != 108 or source_count != 104):
            raise RuntimeError("The pinned full fixture must contain 108 inputs including 104 source files.")
        if not source_count or len(paths) > MAX_FIXTURE_INPUTS:
            raise RuntimeError(f"Full fixture requires source files and at most {MAX_FIXTURE_INPUTS} tracked analysis inputs.")
    elif len(paths) != 44 or sum(path.endswith(".rs") for path in paths) != 40:
        raise RuntimeError("The pinned fixture must contain 44 files including 40 Rust files.")
    files = []
    for name in paths:
        if Path(name).is_absolute() or Path(name).drive or ".." in Path(name).parts or "\\" in name or ":" in name:
            raise RuntimeError(f"Unsafe fixture path: {name}")
        if mode == "scope" and not (name == "Cargo.toml" or name.startswith("src/")):
            raise RuntimeError(f"Unexpected fixture path: {name}")
        data = subprocess.check_output(
            ["git", "show", f"{revision}:{name}"], cwd=repo
        )
        path = fixture / name
        assert_no_links(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        assert_no_links(path)
        path.write_bytes(data)
        files.append({"path": name, "sha256": sha256(data), "bytes": len(data)})
    return fixture, files


def last_state(output: Path) -> dict:
    envelopes = []
    chunks: dict[str, dict[int, str]] = {}
    for path in sorted(output.glob("message-*.json")):
        message = json.loads(path.read_text(encoding="utf-8"))
        data = message.get("data") or {}
        if "transferId" in data and "chunk" in data:
            rows = chunks.setdefault(data["transferId"], {})
            rows[data["index"]] = data["chunk"]
            if len(rows) == data["total"]:
                envelopes.append(json.loads("".join(rows[i] for i in sorted(rows))))
        else:
            envelopes.append(message)
    state = {}
    for envelope in envelopes:
        data = envelope.get("data") or {}
        if isinstance(data, dict) and "analysisTask" in data:
            state = data
    keys = [
        "analysisProgress", "analysisTask", "analysisArchive", "analysisUsage",
        "analysisCounts", "demandScope",
    ]
    return {key: state.get(key) for key in keys}



def execution_limits(mode: str, source_count: int) -> dict:
    # More isolated calls for larger fixtures, never larger per-call fuel/memory/deadlines.
    if mode == "full":
        return {"timerLimit": min(20_256, max(256, source_count * 2 + 256)),
                "processTimeoutSeconds": min(3600, max(240, source_count * 2))}
    return {"timerLimit": 0 if mode == "ai-scope" else 60, "processTimeoutSeconds": 240}


def ai_scope_result_valid(evidence: dict, calls: list[dict]) -> bool:
    """A handoff is only a mock; verify real bounded source preparation and the whole-call budget."""
    reply = evidence.get("reply") or {}
    data = reply.get("data") or {}
    request = data.get("request") or {}
    binding = request.get("scopeBinding") or {}
    scopes = binding.get("scopes") or []
    anchors = request.get("anchors") or []
    project_id = evidence.get("initialProjectId")
    snapshot = evidence.get("finalSnapshot")
    files = {(anchor.get("package", {}).get("id"), anchor.get("path")) for anchor in anchors}
    return bool(
        evidence.get("strictNormalFuel") is True and evidence.get("fakeHandoffs") == 1
        and evidence.get("sourceEvidenceOnly") is True and evidence.get("requestAnchorsPresent") is True
        and evidence.get("finalFilesAnalyzed") == 0 and snapshot
        and snapshot != evidence.get("initialSnapshot") and project_id
        and reply.get("ok") is True and reply.get("requestId") == "harness-ai-request"
        and data.get("delivery") == "host-prefill" and data.get("projectId") == project_id
        and data.get("snapshotId") == snapshot and request.get("projectId") == project_id
        and request.get("graphSnapshotId") == snapshot and request.get("status") == "handed-off"
        and request.get("kind") == "explain"
        and len(scopes) == 1 and scopes[0].get("nodeId") == evidence.get("scopeNodeId")
        and scopes[0].get("kind") == "directory" and scopes[0].get("path") == "src"
        and binding.get("selectedNodeIds") == [evidence.get("scopeNodeId")]
        and binding.get("analyzedFiles") == 0 and binding.get("sampled") is True
        and 1 <= len(anchors) <= 16 and binding.get("evidenceFiles") == len(files) == len(anchors)
        and 0 < binding.get("sourceFiles", 0) <= 16
        and binding.get("filesDiscovered", 0) >= len(files)
        and all(anchor.get("projectId") == project_id and anchor.get("snapshotId") == snapshot
                and anchor.get("kind") == "file" and anchor.get("path", "").startswith("src/")
                for anchor in anchors)
        and len(calls) == 3
        and all("CALL_END " in call.get("line", "") and 0 < call.get("total_fuel", 0) <= NORMAL_FUEL
                and 0 <= call.get("elapsed_ms", 5001) <= 5000
                and 0 < call.get("peak_segment_fuel", 0) <= NORMAL_FUEL for call in calls)
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True, help="Atlas Git repository root and artifact owner")
    parser.add_argument("--source-repo", type=Path, help="Full mode only: another Git input repository; requires --source-commit")
    parser.add_argument("--wasm", type=Path, required=True, help="Exact component to execute")
    parser.add_argument("--mode", choices=["scope", "full", "ai-scope"], default="scope",
                        help="Directory/full analysis or unread-directory AI preparation under the strict ordinary 5B budget")
    parser.add_argument(
        "--source-commit",
        help="Git commit supplying inputs (default: pinned regression revision for the selected mode)",
    )
    parser.add_argument(
        "--project-root", type=Path,
        help="Logical root reported to the component; all I/O still maps to the isolated fixture",
    )
    parser.add_argument("--label", required=True, help="Unique output label, e.g. baseline or fixed")
    parser.add_argument("--expect", choices=["completed", "fuel-exhausted", "working-set-limit"], default="completed")
    parser.add_argument("--offline", action="store_true", help="Build using only cached Cargo dependencies")
    parser.add_argument("--skip-build", action="store_true", help="Use the already-built isolated harness")
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", args.label):
        parser.error("--label must contain only letters, digits, underscores, and hyphens.")
    if args.source_repo is not None and (args.mode != "full" or not args.source_commit):
        parser.error("--source-repo is only supported in full mode with an explicit --source-commit.")
    if args.expect == "fuel-exhausted" and args.mode != "scope":
        parser.error("The fuel-exhausted baseline is the scope regression (4/40).")
    if args.expect == "working-set-limit" and args.mode != "full":
        parser.error("The working-set-limit baseline is the full regression (2/104).")
    assert_no_links(args.repo)
    assert_no_links(args.wasm)
    repo = args.repo.resolve(strict=True)
    wasm = args.wasm.resolve(strict=True)
    source_repo_arg = args.source_repo if args.source_repo is not None else repo
    assert_no_links(source_repo_arg)
    source_repo = source_repo_arg.resolve(strict=True)
    assert_no_links(source_repo / ".git")
    if not (source_repo / ".git").exists():
        parser.error("--source-repo must identify a Git checkout.")
    if not (repo / ".git").exists():
        parser.error("--repo must be the Atlas Git checkout, not a source fixture.")
    revision = args.source_commit or (FULL_FIXTURE_REVISION if args.mode != "scope" else FIXTURE_REVISION)
    source_commit = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", f"{revision}^{{commit}}"],
        cwd=source_repo, text=True,
    ).strip()
    if not re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", source_commit):
        raise RuntimeError("The source revision must resolve to an exact Git commit.")
    if args.expect == "working-set-limit" and source_commit != FULL_FIXTURE_REVISION:
        parser.error("The 2/104 working-set-limit baseline requires the pinned full source revision.")
    tools = Path(__file__).resolve().parent
    artifacts = repo / "dist" / "fuel-repro"
    assert_no_links(artifacts)
    artifacts.mkdir(parents=True, exist_ok=True)
    assert_no_links(artifacts)
    archive_previous_outputs(artifacts, args.label)
    target = artifacts / "target"
    assert_no_links(target)
    if not args.skip_build:
        command = [
            "cargo", "build", "--manifest-path", str(tools / "Cargo.toml"),
            "--locked", "--jobs", "2", "--target-dir", str(target),
        ]
        if args.offline:
            command.append("--offline")
        build_log = artifacts / f"{args.label}-build.log"
        with build_log.open("w", encoding="utf-8") as stream:
            build = subprocess.run(
                command, cwd=repo, stdout=stream, stderr=subprocess.STDOUT, timeout=600
            )
        if build.returncode:
            print(build_log.read_text(encoding="utf-8", errors="replace"))
            return build.returncode
    executable = target / "debug" / ("atlas-fuel-repro.exe" if sys.platform == "win32" else "atlas-fuel-repro")
    if not executable.is_file():
        raise RuntimeError(f"Harness executable not found: {executable}")
    fixture, files = prepare_fixture(source_repo, artifacts, source_commit, args.mode)
    project_root = args.project_root.absolute() if args.project_root is not None else fixture
    project_id = "project-" + sha256(project_root.as_posix().encode("utf-8"))
    source_count = sum(is_source_path(row["path"]) for row in files)
    expected_targets = source_count if args.mode != "scope" else 40
    run_limits = execution_limits(args.mode, source_count)
    output = artifacts / args.label
    assert_no_links(output)
    output.mkdir()
    wasm_hash = sha256(wasm.read_bytes())
    provenance = {
        "mode": args.mode, "expectedTargets": expected_targets,
        "inputCount": len(files), "sourceCount": source_count,
        "commit": source_commit, "sourceRepo": str(source_repo), "files": files, "wasm": str(wasm),
        "runLimits": run_limits,
        "wasmSha256": wasm_hash, "fixture": str(fixture), "logicalProjectRoot": str(project_root),
        "limits": {"normalFuel": NORMAL_FUEL, "backgroundFuel": BACKGROUND_FUEL, "memoryBytes": MEMORY_BYTES,
                   "taskFuelRefills": args.mode != "ai-scope", "strictOrdinaryCall": args.mode == "ai-scope"},
    }
    (artifacts / f"{args.label}-fixture.json").write_text(
        json.dumps(provenance, indent=2), encoding="utf-8"
    )
    print(f"RUN {args.label} wasm={wasm_hash} source={source_commit} files={len(files)} targets={expected_targets}", flush=True)
    log_path = artifacts / f"{args.label}.log"
    timed_out = False
    with log_path.open("w", encoding="utf-8") as stream:
        try:
            run = subprocess.run(
                [str(executable), str(wasm), str(fixture), str(output), str(project_root), args.mode, project_id],
                cwd=artifacts, stdout=stream, stderr=subprocess.STDOUT, timeout=run_limits["processTimeoutSeconds"],
            )
            component_exit_code = run.returncode
        except subprocess.TimeoutExpired:
            component_exit_code = 124
            timed_out = True
    lines = log_path.read_text(encoding="utf-8", errors="replace").splitlines()
    calls = []
    for line in lines:
        if line.startswith(("CALL_END ", "CALL_TRAP ")):
            entry = {"line": line}
            entry.update({key: int(value) for key, value in re.findall(r"(\w+)=(\d+)", line)})
            calls.append(entry)
    summary_line = next((line for line in lines if line.startswith("RUN_SUMMARY ")), "")
    summary = {key: int(value) for key, value in re.findall(r"(\w+)=(\d+)", summary_line)}
    checkpoint_path = fixture / ".atlas" / "cache" / "analysis-progress.json"
    checkpoint = {}
    if checkpoint_path.exists():
        checkpoint = json.loads(checkpoint_path.read_text(encoding="utf-8")) or {}
    state = last_state(output)
    task = state.get("analysisTask") or {}
    result = task.get("result") or {}
    completed = (
        component_exit_code == 0 and task.get("status") == "completed"
        and result.get("completed") == expected_targets and result.get("total") == expected_targets
    )
    working_set_limited = (
        component_exit_code == 0 and task.get("status") == "cancelled"
        and task.get("reason") == "working-set-limit"
        and result.get("completed") == 2 and result.get("total") == 104
        and checkpoint.get("cursor") == 2 and checkpoint.get("total") == 104
        and any(hit.get("code") == "maxEdgeBytes" and hit.get("limit") == (4 << 20)
                and hit.get("observed", 0) > hit["limit"] for hit in result.get("budgetExceeded", []))
    )
    exhausted = any("all fuel consumed by WebAssembly" in line for line in lines)
    within_memory = 0 < summary.get("peak_linear_memory_bytes", 0) <= MEMORY_BYTES
    ai_scope = {}
    ai_scope_path = output / "ai-scope-result.json"
    if args.mode == "ai-scope" and ai_scope_path.is_file():
        ai_scope = json.loads(ai_scope_path.read_text(encoding="utf-8"))
    ai_scope_prepared = component_exit_code == 0 and ai_scope_result_valid(ai_scope, calls)
    expected = (
        ai_scope_prepared if args.mode == "ai-scope" else
        completed if args.expect == "completed" else working_set_limited if args.expect == "working-set-limit" else (
            component_exit_code != 0 and exhausted
            and checkpoint.get("cursor") == 4 and checkpoint.get("total") == 40
            and summary.get("peak_segment_fuel") == BACKGROUND_FUEL
        )
    )
    validation_passed = bool(expected and within_memory and not timed_out)
    evidence = {
        "label": args.label, "expected": args.expect, "validationPassed": validation_passed,
        "mode": args.mode, "expectedTargets": expected_targets, "completedTargets": completed,
        "inputCount": len(files), "sourceCount": source_count,
        "completed40": completed and args.mode == "scope", "fuelExhausted": exhausted,
        "workingSetLimited": working_set_limited,
        "aiScopePrepared": ai_scope_prepared if args.mode == "ai-scope" else None,
        "aiScope": ai_scope if args.mode == "ai-scope" else None,
        "wasmSha256": wasm_hash, "sourceCommit": source_commit, "sourceRepo": str(source_repo),
        "logicalProjectRoot": str(project_root), "runLimits": run_limits,
        "componentExitCode": component_exit_code, "timedOut": timed_out,
        "limits": provenance["limits"], "summary": summary, "calls": calls,
        "checkpoint": checkpoint, "lastState": state,
    }
    (artifacts / f"{args.label}-evidence.json").write_text(
        json.dumps(evidence, indent=2, ensure_ascii=False), encoding="utf-8"
    )
    print("VALIDATION", validation_passed, "COMPONENT_EXIT", component_exit_code, "SUMMARY", summary)
    print("PROGRESS", json.dumps(state.get("analysisProgress"), ensure_ascii=False))
    print("TASK", json.dumps(state.get("analysisTask"), ensure_ascii=False))
    print("\n".join(lines[-25:]))
    return 0 if validation_passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
