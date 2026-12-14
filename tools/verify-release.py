#!/usr/bin/env python3
"""Check the final Atlas package and, only with --url, its downloaded bytes.

Uses Python 3.11+ standard library. Does not extract, execute, sign, or publish
packages. Signature and full SDK validation remain `openidea-plugin check`.
"""

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import sys
import tomllib
from urllib.error import HTTPError
from urllib.parse import urlsplit, urlunsplit
from urllib.request import Request, urlopen
import zipfile


CHUNK_SIZE = 1024 * 1024
MAX_PACKAGE_BYTES = 256 * 1024 * 1024  # Same download ceiling as the registry.
MAX_MANIFEST_BYTES = 1024 * 1024


class VerificationError(ValueError):
    """The package or download failed a release condition."""


def _required_text(value, label):
    if not isinstance(value, str) or not value.strip():
        raise VerificationError(f"{label} must be a nonempty string")
    return value


def _entry(archive, value, label):
    name = _required_text(value, label)
    path = PurePosixPath(name)
    if path.is_absolute() or "\\" in name or ":" in name or any(
        part in ("", ".", "..") for part in name.split("/")
    ):
        raise VerificationError(f"{label} must name a relative package file")
    try:
        info = archive.getinfo(name)
    except KeyError as exc:
        raise VerificationError(f"missing package entry: {label} = {name}") from exc
    if info.is_dir() or info.file_size == 0:
        raise VerificationError(f"package entry is empty or a directory: {name}")
    return {"field": label, "path": name, "size_bytes": info.file_size}


def _inspect_manifest(archive, expected_id, expected_version):
    names = archive.namelist()
    if len(names) != len(set(names)):
        raise VerificationError("duplicate ZIP entries are ambiguous")
    info = _entry(archive, "plugin.toml", "manifest")
    if info["size_bytes"] > MAX_MANIFEST_BYTES:
        raise VerificationError("plugin.toml exceeds 1 MiB")
    manifest = tomllib.loads(archive.read("plugin.toml").decode("utf-8"))
    plugin_id = _required_text(manifest.get("id"), "plugin id")
    version = _required_text(manifest.get("version"), "plugin version")
    if plugin_id != expected_id:
        raise VerificationError(f"plugin id mismatch: expected {expected_id}, got {plugin_id}")
    if version != expected_version:
        raise VerificationError(f"version mismatch: expected {expected_version}, got {version}")
    entries = [_entry(archive, manifest.get("wasm"), "wasm")]
    contributes = manifest.get("contributes", {})
    if not isinstance(contributes, dict):
        raise VerificationError("contributes must be a TOML table")
    views = contributes.get("views", [])
    if not isinstance(views, list):
        raise VerificationError("contributes.views must be a list")
    for index, view in enumerate(views):
        if not isinstance(view, dict):
            raise VerificationError("each contributed view must be a TOML table")
        if "web" in view:
            entries.append(_entry(archive, view["web"], f"contributes.views[{index}].web"))
    engines = manifest.get("engines", {})
    if not isinstance(engines, dict):
        raise VerificationError("engines must be a TOML table")
    return {"id": plugin_id, "version": version,
            "openidea_api": engines.get("openidea"), "entries": entries}


def _download_hash(url, expected_size, expected_sha256, timeout):
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or not parts.hostname:
        raise VerificationError("--url must be an HTTP(S) download URL")
    if parts.username or parts.password:
        raise VerificationError("--url must not contain embedded credentials")
    digest = hashlib.sha256()
    size = 0
    request = Request(url, method="GET", headers={
        "User-Agent": "Atlas-release-preflight/1", "Accept-Encoding": "identity",
    })
    try:
        response = urlopen(request, timeout=timeout)
    except HTTPError as exc:
        status = exc.code
        exc.close()
        raise VerificationError(f"download returned HTTP {status}, expected 200") from None
    with response:
        if response.status != 200:
            raise VerificationError(f"download returned HTTP {response.status}, expected 200")
        while chunk := response.read(CHUNK_SIZE):
            size += len(chunk)
            if size > expected_size:
                raise VerificationError("download is larger than the final local package")
            digest.update(chunk)
    actual = digest.hexdigest()
    if size != expected_size or actual != expected_sha256:
        raise VerificationError(
            f"download does not match the final local package: "
            f"expected SHA256 {expected_sha256}, got {actual}; "
            f"expected {expected_size} bytes, got {size}"
        )
    # Do not persist ephemeral signed redirect/query credentials in reports.
    display_url = urlunsplit(parts._replace(query="", fragment=""))
    return {"url": display_url, "status": 200, "size_bytes": size, "sha256": actual}


def verify_release(package, *, expected_version, expected_id="treedeep.atlas",
                   expected_sha256=None, url=None, timeout=30):
    """Return a verification report; failures never rewrite expected values."""
    package = Path(package)
    _required_text(expected_id, "expected id")
    _required_text(expected_version, "expected version")
    if timeout <= 0:
        raise VerificationError("timeout must be positive")
    if expected_sha256 is not None:
        if not re.fullmatch(r"[a-fA-F0-9]{64}", expected_sha256):
            raise VerificationError("expected SHA256 must contain exactly 64 hexadecimal digits")
        expected_sha256 = expected_sha256.lower()
    if package.suffix.lower() != ".oiplugin":
        raise VerificationError("package must be the final .oiplugin file")
    size = 0
    digest = hashlib.sha256()
    with package.open("rb") as stream:
        while chunk := stream.read(CHUNK_SIZE):
            size += len(chunk)
            if size > MAX_PACKAGE_BYTES:
                raise VerificationError("package exceeds the registry's 256 MiB ceiling")
            digest.update(chunk)
        actual = digest.hexdigest()
        if expected_sha256 is not None and actual != expected_sha256:
            raise VerificationError(
                f"local SHA256 mismatch: expected {expected_sha256}, got {actual}"
            )
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive:
            plugin = _inspect_manifest(archive, expected_id, expected_version)
    remote = _download_hash(url, size, actual, timeout) if url is not None else None
    candidate = None
    if remote is not None:
        parts = urlsplit(url)
        if parts.scheme == "https" and not parts.query and not parts.fragment:
            candidate = {"version": plugin["version"], "package": url, "sha256": actual}
    return {
        "ok": True, "package": str(package.resolve()), "plugin": plugin,
        "size_bytes": size, "sha256": actual,
        "expected_sha256_verified": expected_sha256 is not None,
        "remote": remote, "registry_version": candidate,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path, help="final signed .oiplugin to inspect")
    parser.add_argument("--expected-version", required=True)
    parser.add_argument("--expected-id", default="treedeep.atlas")
    parser.add_argument("--expected-sha256", help="previously recorded final-package SHA256")
    parser.add_argument("--url", help="explicitly GET and compare this download; absent means offline")
    parser.add_argument("--timeout", type=float, default=30, help="HTTP timeout in seconds (default: 30)")
    args = parser.parse_args(argv)
    try:
        report = verify_release(**vars(args))
    except (VerificationError, OSError, ValueError, zipfile.BadZipFile, RuntimeError) as exc:
        print(f"release verification failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
