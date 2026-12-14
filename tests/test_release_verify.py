"""Release identity and byte-integrity gates; no external network or SDK needed."""

from contextlib import contextmanager, redirect_stderr, redirect_stdout
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import io
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch
import warnings
import zipfile


SCRIPT = Path(__file__).resolve().parents[1] / "tools" / "verify-release.py"
SPEC = importlib.util.spec_from_file_location("verify_release", SCRIPT)
verify = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verify)


@contextmanager
def serve(body, status=200):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}/atlas.oiplugin"
    finally:
        server.shutdown()
        server.server_close()
        worker.join(timeout=2)


class ReleaseVerifyTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.package = Path(self.temp.name) / "treedeep.atlas-0.1.34.oiplugin"
        self.manifest = ('id = "treedeep.atlas"\nversion = "0.1.34"\n'
                         'engines.openidea = "^1.23"\nwasm = "dist/plugin.wasm"\n'
                         '[[contributes.views]]\nid = "atlas"\nweb = "web/atlas.html"\n')
        self.write_package()

    def write_package(self, include_web=True, duplicate_manifest=False):
        with zipfile.ZipFile(self.package, "w") as archive:
            archive.writestr("plugin.toml", self.manifest)
            archive.writestr("dist/plugin.wasm", b"\0asm\1\0\0\0")
            if include_web:
                archive.writestr("web/atlas.html", "<!doctype html><title>Atlas</title>")
            if duplicate_manifest:
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)
                    archive.writestr("plugin.toml", self.manifest)

    def check(self, **kwargs):
        return verify.verify_release(self.package, expected_version="0.1.34", **kwargs)

    def test_offline_identity_entries_and_final_bytes(self):
        expected = hashlib.sha256(self.package.read_bytes()).hexdigest()
        with patch.object(verify, "urlopen", side_effect=AssertionError("offline must not download")):
            result = self.check(expected_sha256=expected.upper())
        self.assertEqual(result["sha256"], expected)
        self.assertEqual(result["plugin"]["openidea_api"], "^1.23")
        self.assertEqual([entry["path"] for entry in result["plugin"]["entries"]],
                         ["dist/plugin.wasm", "web/atlas.html"])
        self.assertIsNone(result["remote"])
        self.assertIsNone(result["registry_version"])

    def test_wrong_expected_hash_is_rejected(self):
        with self.assertRaisesRegex(verify.VerificationError, "local SHA256 mismatch"):
            self.check(expected_sha256="0" * 64)

    def test_wrong_identity_or_version_is_rejected(self):
        with self.assertRaisesRegex(verify.VerificationError, "plugin id mismatch"):
            self.check(expected_id="someone.else")
        with self.assertRaisesRegex(verify.VerificationError, "version mismatch"):
            verify.verify_release(self.package, expected_version="0.1.33")

    def test_missing_web_entry_and_duplicate_manifest_are_rejected(self):
        self.write_package(include_web=False)
        with self.assertRaisesRegex(verify.VerificationError, "missing package entry"):
            self.check()
        self.write_package(duplicate_manifest=True)
        with self.assertRaisesRegex(verify.VerificationError, "duplicate ZIP"):
            self.check()

    def test_remote_matching_bytes_pass(self):
        with serve(self.package.read_bytes()) as url:
            result = self.check(url=url)
        self.assertEqual(result["remote"]["sha256"], result["sha256"])
        self.assertEqual(result["remote"]["status"], 200)
        self.assertIsNone(result["registry_version"], "plain HTTP is not a registry candidate")

    def test_remote_same_length_wrong_bytes_fail(self):
        data = bytearray(self.package.read_bytes())
        data[-1] ^= 1
        with serve(bytes(data)) as url:
            with self.assertRaisesRegex(verify.VerificationError, "download does not match"):
                self.check(url=url)

    def test_remote_not_found_or_partial_response_fails(self):
        for status in (404, 206):
            with self.subTest(status=status), serve(self.package.read_bytes(), status) as url:
                with self.assertRaises((OSError, verify.VerificationError)):
                    self.check(url=url)

    def test_cli_returns_nonzero_for_wrong_hash_without_changing_package(self):
        original = self.package.read_bytes()
        errors = io.StringIO()
        with redirect_stdout(io.StringIO()), redirect_stderr(errors):
            status = verify.main([str(self.package), "--expected-version", "0.1.34",
                                  "--expected-sha256", "0" * 64])
        self.assertEqual(status, 1)
        self.assertIn("local SHA256 mismatch", errors.getvalue())
        self.assertEqual(self.package.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
