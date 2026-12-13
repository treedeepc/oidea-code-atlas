"""Fixture isolation regression checks; they do not execute a Wasm component."""
import os
from pathlib import Path
import stat
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

import run as harness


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
                return "\n".join(names)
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
