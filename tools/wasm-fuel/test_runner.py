"""Fixture isolation regression checks; they do not execute a Wasm component."""
import os
import copy
import contextlib
import io
from pathlib import Path
import stat
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

import run as harness


def tree_listing(names, object_mode="100644"):
    return "".join(f"{object_mode}\t{name}\0" for name in names)


class FixtureIsolationTests(unittest.TestCase):
    def setUp(self):
        artifacts = Path(__file__).resolve().parents[2] / "dist" / "fuel-repro" / "path-tests"
        harness.assert_no_links(artifacts)
        artifacts.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=artifacts)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.artifacts = self.repo / "dist" / "fuel-repro"
        self.artifacts.mkdir(parents=True)

    def test_previous_fixture_is_retired_and_extra_source_is_not_reused(self):
        old = self.artifacts / "fixture-controlled"
        (old / "src").mkdir(parents=True)
        (old / "src" / "extra.rs").write_text("old extra source", encoding="utf-8")
        names = ["Cargo.toml"] + [f"src/f{i}.rs" for i in range(40)]
        names += ["src/a.txt", "src/b.txt", "src/c.txt"]

        source_commit = "a" * 40

        def git_output(command, **_kwargs):
            if command[1] == "ls-tree":
                self.assertIn(source_commit, command)
                return tree_listing(names)
            self.assertTrue(command[-1].startswith(source_commit + ":"))
            return f"fixed snapshot: {command[-1]}".encode("utf-8")

        with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
            fixture, inventory = harness.prepare_fixture(self.repo, self.artifacts, source_commit)

        actual = sorted(path.relative_to(fixture).as_posix() for path in fixture.rglob("*") if path.is_file())
        self.assertEqual(actual, sorted(names))
        self.assertEqual(len(inventory), 44)
        self.assertFalse((fixture / "src" / "extra.rs").exists())
        retired = list((self.artifacts / "retired-fixtures").iterdir())
        self.assertEqual(len(retired), 1)
        self.assertEqual((retired[0] / "src" / "extra.rs").read_text(), "old extra source")

    def test_full_fixture_copies_only_tracked_analysis_inputs_and_required_manifests(self):
        sources = [f"src/f{i}.rs" for i in range(61)]
        sources += [f"web/f{i}.js" for i in range(26)]
        sources += [f"tests/f{i}.mjs" for i in range(12)]
        sources += [f"web/f{i}.css" for i in range(4)] + ["web/index.html"]
        manifests = ["Cargo.toml", "Cargo.lock", "tools/wasm-fuel/Cargo.toml", "tools/wasm-fuel/Cargo.lock"]
        omitted = [".atlas/cache/private.rs", "node_modules/pkg/index.js", "target/generated.rs",
                   ".git/config", "local.env", "private.key", "dist/output.oiplugin"]
        names = sources + manifests + omitted
        copied = []

        def git_output(command, **_kwargs):
            if command[1] == "ls-tree":
                self.assertIn(harness.FULL_FIXTURE_REVISION, command)
                self.assertNotIn("src", command)
                return tree_listing(names)
            name = command[-1].split(":", 1)[1]
            copied.append(name)
            return name.encode("utf-8")

        with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
            fixture, inventory = harness.prepare_fixture(
                self.repo, self.artifacts, harness.FULL_FIXTURE_REVISION, "full")

        self.assertEqual(set(copied), set(sources + manifests))
        self.assertEqual(len(inventory), 108)
        self.assertEqual(sum(Path(row["path"]).suffix in harness.SOURCE_SUFFIXES for row in inventory), 104)
        self.assertFalse((fixture / ".atlas").exists())
        self.assertTrue((fixture / "tools/wasm-fuel/Cargo.lock").is_file())

    def test_full_fixture_rejects_a_changed_target_count(self):
        # The historical fixture remains pinned to exactly 104 source targets.
        with mock.patch.object(harness.subprocess, "check_output", return_value=tree_listing(["Cargo.toml", "src/lib.rs"])):
            with self.assertRaisesRegex(RuntimeError, "104 source files"):
                harness.prepare_fixture(self.repo, self.artifacts, harness.FULL_FIXTURE_REVISION, "full")

    def test_explicit_future_full_revision_accepts_its_actual_tracked_source_count(self):
        revision = "b" * 40
        sources = [f"src/f{i}.rs" for i in range(111)]
        manifests = ["Cargo.toml", "Cargo.lock"]
        omitted = [".atlas/cache/reused.rs", "node_modules/pkg/index.js", "private.key"]
        copied = []

        def git_output(command, **_kwargs):
            if command[1] == "ls-tree":
                self.assertIn(revision, command)
                return tree_listing(sources + manifests + omitted)
            name = command[-1].split(":", 1)[1]
            copied.append(name)
            return name.encode("utf-8")

        with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
            fixture, inventory = harness.prepare_fixture(self.repo, self.artifacts, revision, "full")
        self.assertEqual(set(copied), set(sources + manifests))
        self.assertEqual(len(inventory), 113)
        self.assertEqual(sum(Path(row["path"]).suffix in harness.SOURCE_SUFFIXES for row in inventory), 111)
        self.assertFalse((fixture / ".atlas").exists())

    def test_jvm_full_fixture_counts_scripts_separately_from_build_descriptors(self):
        sources = ["src/App.java", "src/Service.kt", "scripts/main.kts",
                   "src/Helper.groovy", "scripts/check.gvy", "scripts/check.gy",
                   "scripts/check.gsh", "gradle/publish.gradle", "Jenkinsfile"]
        manifests = ["pom.xml", "build.gradle", "build.gradle.kts",
                     "settings.gradle", "settings.gradle.kts"]
        omitted = [".gradle/cache/Generated.java", "build/generated/Generated.kt"]

        def git_output(command, **_kwargs):
            if command[1] == "ls-tree":
                return tree_listing(sources + manifests + omitted)
            return b"fixture"

        with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
            _, inventory = harness.prepare_fixture(self.repo, self.artifacts, "b" * 40, "full")
        self.assertEqual({row["path"] for row in inventory}, set(sources + manifests))
        self.assertEqual(sum(harness.is_source_path(row["path"]) for row in inventory), len(sources))
        self.assertTrue(all(not harness.is_source_path(name) for name in manifests))

    def test_dynamic_full_fixture_requires_sources_and_rejects_excessive_input_count(self):
        for names in [["Cargo.toml"], [f"src/f{i}.rs" for i in range(harness.MAX_FIXTURE_INPUTS + 1)]]:
            with self.subTest(count=len(names)):
                with mock.patch.object(harness.subprocess, "check_output", return_value=tree_listing(names)):
                    with self.assertRaisesRegex(RuntimeError, "at most 10000 tracked analysis inputs"):
                        harness.prepare_fixture(self.repo, self.artifacts, "b" * 40, "full")

    def test_working_set_baseline_rejects_another_revision_before_fixture_or_wasm(self):
        (self.repo / ".git").mkdir()
        wasm = self.root / "test.wasm"
        wasm.write_bytes(b"not executed")
        arguments = ["run.py", "--repo", str(self.repo), "--wasm", str(wasm), "--mode", "full",
                     "--source-commit", "b" * 40, "--label", "baseline", "--expect", "working-set-limit"]
        with mock.patch.object(harness.sys, "argv", arguments), contextlib.redirect_stderr(io.StringIO()):
            with mock.patch.object(harness.subprocess, "check_output", return_value="b" * 40):
                with mock.patch.object(harness, "prepare_fixture") as prepare:
                    with mock.patch.object(harness.subprocess, "run") as execute:
                        with self.assertRaises(SystemExit) as result:
                            harness.main()
                        self.assertEqual(result.exception.code, 2)
                        prepare.assert_not_called()
                        execute.assert_not_called()


    def test_ai_scope_uses_only_tracked_isolated_inputs(self):
        names = ["Cargo.toml", "src/lib.rs", "src/ai.rs", "web/app.js",
                 ".atlas/cache/source.rs", "private.key"]
        def git_output(command, **_kwargs):
            return tree_listing(names) if command[1] == "ls-tree" else b"fixture"
        with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
            fixture, inventory = harness.prepare_fixture(self.repo, self.artifacts, "c" * 40, "ai-scope")
        self.assertEqual({row["path"] for row in inventory}, set(names[:4]))
        self.assertFalse((fixture / ".atlas").exists())
        self.assertFalse((fixture / "private.key").exists())

    def test_ai_scope_validation_requires_real_scope_new_snapshot_and_full_call_budget(self):
        anchor = {"package": {"id": "pkg"}, "path": "src/lib.rs", "kind": "file",
                  "projectId": "project-test", "snapshotId": "new"}
        evidence = {
            "strictNormalFuel": True, "fakeHandoffs": 1, "sourceEvidenceOnly": True,
            "requestAnchorsPresent": True, "finalFilesAnalyzed": 0,
            "initialSnapshot": "old", "finalSnapshot": "new", "initialProjectId": "project-test",
            "scopeNodeId": "directory",
            "reply": {"ok": True, "requestId": "harness-ai-request", "data": {
                "delivery": "host-prefill", "projectId": "project-test", "snapshotId": "new",
                "request": {"projectId": "project-test", "graphSnapshotId": "new",
                    "status": "handed-off", "kind": "explain", "anchors": [anchor],
                    "scopeBinding": {"scopes": [{"nodeId": "directory", "kind": "directory", "path": "src"}],
                        "selectedNodeIds": ["directory"], "analyzedFiles": 0, "sampled": True,
                        "evidenceFiles": 1, "sourceFiles": 1, "filesDiscovered": 40}}}}
        }
        calls = [{"line": "CALL_END 1", "total_fuel": 100, "peak_segment_fuel": 100,
                  "elapsed_ms": 1} for _ in range(3)]
        self.assertTrue(harness.ai_scope_result_valid(evidence, calls))
        for key, value in [("strictNormalFuel", False), ("fakeHandoffs", 0), ("finalFilesAnalyzed", 1),
                           ("finalSnapshot", "old"), ("requestAnchorsPresent", False)]:
            with self.subTest(field=key):
                bad = copy.deepcopy(evidence); bad[key] = value
                self.assertFalse(harness.ai_scope_result_valid(bad, calls))
        for field, value in [("total_fuel", harness.NORMAL_FUEL + 1), ("elapsed_ms", 5001),
                             ("line", "CALL_TRAP 3")]:
            bad_calls = copy.deepcopy(calls); bad_calls[-1][field] = value
            self.assertFalse(harness.ai_scope_result_valid(evidence, bad_calls))
        for mutate in [
            lambda request: request["anchors"][0].update(path="outside/file.rs"),
            lambda request: request["anchors"][0].update(snapshotId="old"),
            lambda request: request["scopeBinding"].update(analyzedFiles=1),
            lambda request: request["scopeBinding"].update(selectedNodeIds=["another"]),
        ]:
            bad = copy.deepcopy(evidence); mutate(bad["reply"]["data"]["request"])
            self.assertFalse(harness.ai_scope_result_valid(bad, calls))


    def test_source_repo_requires_explicit_commit_and_full_mode_before_access(self):
        for mode, revision in [("full", None), ("scope", "c" * 40), ("ai-scope", "c" * 40)]:
            args = ["run.py", "--repo", str(self.repo), "--wasm", "unused.wasm",
                    "--source-repo", str(self.root / "unopened"), "--mode", mode, "--label", "source"]
            if revision:
                args += ["--source-commit", revision]
            with self.subTest(mode=mode), mock.patch.object(harness.sys, "argv", args):
                with contextlib.redirect_stderr(io.StringIO()), mock.patch.object(harness.subprocess, "check_output") as git:
                    with self.assertRaises(SystemExit) as result:
                        harness.main()
                    self.assertEqual(result.exception.code, 2)
                    git.assert_not_called()

    def test_source_repo_git_reads_and_artifacts_have_separate_roots(self):
        (self.repo / ".git").mkdir()
        source_repo = self.root / "source"
        (source_repo / ".git").mkdir(parents=True)
        wasm = self.root / "test.wasm"; wasm.write_bytes(b"never executed")
        executable = self.artifacts / "target" / "debug" / ("atlas-fuel-repro.exe" if harness.sys.platform == "win32" else "atlas-fuel-repro")
        executable.parent.mkdir(parents=True); executable.write_bytes(b"never executed")
        def git_output(command, **kwargs):
            self.assertEqual(Path(kwargs["cwd"]), source_repo)
            if command[1] == "rev-parse": return "c" * 40
            if command[1] == "ls-tree": return tree_listing(["Cargo.toml", "src/lib.rs", ".env", ".atlas/private.rs"])
            return b"fixed source"
        arguments = ["run.py", "--repo", str(self.repo), "--source-repo", str(source_repo),
                     "--source-commit", "c" * 40, "--wasm", str(wasm), "--mode", "full",
                     "--label", "separate", "--skip-build"]
        with mock.patch.object(harness.sys, "argv", arguments), contextlib.redirect_stdout(io.StringIO()):
            with mock.patch.object(harness.subprocess, "check_output", side_effect=git_output):
                with mock.patch.object(harness.subprocess, "run", return_value=SimpleNamespace(returncode=1)) as execute:
                    self.assertEqual(harness.main(), 1)
                    self.assertEqual(Path(execute.call_args.kwargs["cwd"]), self.artifacts)
        self.assertTrue((self.artifacts / "fixture-controlled" / "src/lib.rs").is_file())
        self.assertTrue((self.artifacts / "separate-evidence.json").is_file())
        self.assertFalse((source_repo / ".atlas").exists())
        self.assertFalse((source_repo / "dist").exists())

    def test_selected_tracked_links_are_rejected_without_reading_blob(self):
        with mock.patch.object(harness.subprocess, "check_output", return_value=tree_listing(["src/link.rs"], "120000")) as git:
            with self.assertRaisesRegex(RuntimeError, "non-regular tracked input"):
                harness.prepare_fixture(self.repo, self.artifacts, "c" * 40, "full")
            self.assertEqual(git.call_count, 1)

    def test_larger_fixture_only_increases_bounded_call_count_and_total_run_window(self):
        self.assertEqual(harness.execution_limits("full", 1863),
                         {"timerLimit": 3982, "processTimeoutSeconds": 3600})
        self.assertEqual(harness.execution_limits("full", 10000),
                         {"timerLimit": 20256, "processTimeoutSeconds": 3600})
        self.assertEqual(harness.execution_limits("scope", 40),
                         {"timerLimit": 60, "processTimeoutSeconds": 240})
        self.assertEqual(harness.NORMAL_FUEL, 5_000_000_000)
        self.assertEqual(harness.BACKGROUND_FUEL, 60_000_000_000)
        self.assertEqual(harness.MEMORY_BYTES, 256 << 20)

    def test_reparse_ancestor_is_rejected_before_fixture_writes(self):
        original_lstat = Path.lstat
        redirected = self.artifacts.parent

        def lstat(path, *args, **kwargs):
            metadata = original_lstat(path, *args, **kwargs)
            if path == redirected:
                return SimpleNamespace(st_mode=stat.S_IFDIR, st_file_attributes=0x400)
            return metadata

        with mock.patch.object(Path, "lstat", autospec=True, side_effect=lstat):
            with mock.patch.object(Path, "mkdir") as mkdir:
                with mock.patch.object(harness.subprocess, "check_output") as git:
                    with self.assertRaisesRegex(RuntimeError, "symlink/reparse"):
                        harness.prepare_fixture(self.repo, self.artifacts)
                    mkdir.assert_not_called()
                    git.assert_not_called()

    def test_real_symlink_is_refused_without_following_it(self):
        outside = self.root / "outside"
        outside.mkdir()
        sentinel = outside / "sentinel.txt"
        sentinel.write_text("untouched", encoding="utf-8")
        link = self.artifacts / "fixture-controlled"
        try:
            os.symlink(outside, link, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"Creating a symlink is unavailable: {error}")
        self.addCleanup(lambda: link.unlink(missing_ok=True))
        with self.assertRaisesRegex(RuntimeError, "symlink/reparse"):
            harness.prepare_fixture(self.repo, self.artifacts)
        self.assertEqual(sentinel.read_text(), "untouched")


if __name__ == "__main__":
    unittest.main()
