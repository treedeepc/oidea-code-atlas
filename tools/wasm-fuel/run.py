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
NORMAL_FUEL = 5_000_000_000
BACKGROUND_FUEL = 60_000_000_000
MEMORY_BYTES = 256 << 20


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
    repo: Path, artifacts: Path, revision: str = FIXTURE_REVISION
) -> tuple[Path, list[dict]]:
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
    paths = subprocess.check_output(
        [
            "git", "ls-tree", "-r", "--name-only",
            revision, "--", "src", "Cargo.toml",
        ],
        cwd=repo,
        text=True,
    ).splitlines()
    if len(paths) != 44 or sum(path.endswith(".rs") for path in paths) != 40:
        raise RuntimeError("The pinned fixture must contain 44 files including 40 Rust files.")
    files = []
    for name in paths:
        if not (name == "Cargo.toml" or name.startswith("src/")):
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True, help="Atlas Git repository root")
    parser.add_argument("--wasm", type=Path, required=True, help="Exact component to execute")
    parser.add_argument(
        "--source-commit", default=FIXTURE_REVISION,
        help="Git commit supplying the 40-file source snapshot (default: original regression commit)",
    )
    parser.add_argument(
        "--project-root", type=Path,
        help="Logical root reported to the component; all I/O still maps to the isolated fixture",
    )
    parser.add_argument("--label", required=True, help="Unique output label, e.g. baseline or fixed")
    parser.add_argument("--expect", choices=["completed", "fuel-exhausted"], default="completed")
    parser.add_argument("--offline", action="store_true", help="Build using only cached Cargo dependencies")
    parser.add_argument("--skip-build", action="store_true", help="Use the already-built isolated harness")
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", args.label):
        parser.error("--label must contain only letters, digits, underscores, and hyphens.")
    repo = args.repo.resolve(strict=True)
    wasm = args.wasm.resolve(strict=True)
    if not (repo / ".git").exists():
        parser.error("--repo must be the Atlas Git checkout, not a source fixture.")
    source_commit = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", f"{args.source_commit}^{{commit}}"],
        cwd=repo, text=True,
    ).strip()
    if not re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", source_commit):
        raise RuntimeError("The source revision must resolve to an exact Git commit.")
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
    fixture, files = prepare_fixture(repo, artifacts, source_commit)
    project_root = args.project_root.absolute() if args.project_root is not None else fixture
    output = artifacts / args.label
    assert_no_links(output)
    output.mkdir()
    wasm_hash = sha256(wasm.read_bytes())
    provenance = {
        "commit": source_commit, "files": files, "wasm": str(wasm),
        "wasmSha256": wasm_hash, "fixture": str(fixture), "logicalProjectRoot": str(project_root),
        "limits": {"normalFuel": NORMAL_FUEL, "backgroundFuel": BACKGROUND_FUEL, "memoryBytes": MEMORY_BYTES},
    }
    (artifacts / f"{args.label}-fixture.json").write_text(
        json.dumps(provenance, indent=2), encoding="utf-8"
    )
    print(f"RUN {args.label} wasm={wasm_hash} source={source_commit} files={len(files)}", flush=True)
    log_path = artifacts / f"{args.label}.log"
    timed_out = False
    with log_path.open("w", encoding="utf-8") as stream:
        try:
            run = subprocess.run(
                [str(executable), str(wasm), str(fixture), str(output), str(project_root)],
                cwd=artifacts, stdout=stream, stderr=subprocess.STDOUT, timeout=240,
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
        and result.get("completed") == 40 and result.get("total") == 40
    )
    exhausted = any("all fuel consumed by WebAssembly" in line for line in lines)
    within_memory = 0 < summary.get("peak_linear_memory_bytes", 0) <= MEMORY_BYTES
    expected = (
        completed if args.expect == "completed" else (
            component_exit_code != 0 and exhausted
            and checkpoint.get("cursor") == 4 and checkpoint.get("total") == 40
            and summary.get("peak_segment_fuel") == BACKGROUND_FUEL
        )
    )
    validation_passed = bool(expected and within_memory and not timed_out)
    evidence = {
        "label": args.label, "expected": args.expect, "validationPassed": validation_passed,
        "completed40": completed, "fuelExhausted": exhausted,
        "wasmSha256": wasm_hash, "sourceCommit": source_commit, "logicalProjectRoot": str(project_root),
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
