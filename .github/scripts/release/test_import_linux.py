#!/usr/bin/env python3
"""Exercise the Linux import boundary with real assembler and split-debug output."""

from __future__ import annotations

import hashlib
import io
import json
import tarfile
import tempfile
import unittest
from pathlib import Path

from test_catalog_assets import BUNDLER, HOST_TARGET, VERIFIER, SyntheticRepo, run_cli

IMPORTER = Path(__file__).with_name("import_linux.py")
VERSION = "1.2.3"
SHA = "0123456789abcdef" * 2 + "01234567"
PACKAGE = f"eukhe-{VERSION}-linux-x64.tar.gz"
DECODER = f"eukhe-{VERSION}-linux-x64.debug.gz"
COMMIT = "release-sha.txt"


class LinuxImport(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory(prefix="linux-import-")
        cls.addClassCleanup(tmp.cleanup)
        root = Path(tmp.name)
        # A real ELF reporting a different version distinguishes the builder's
        # mandatory livecheck from the importer's static checks.
        repo = SyntheticRepo(root / "repo", version="0.0.0")
        repo.version = VERSION
        repo.decoder = repo.decoder.rename(repo.decoder.with_name(DECODER))
        catalog = root / "catalog"
        dist = root / "dist"
        generated = run_cli(BUNDLER, ["generate", "--out", str(catalog)])
        if generated.returncode:
            raise AssertionError(generated.stderr)
        assembled = repo.assemble(dist, catalog_assets=catalog)
        if assembled.returncode:
            raise AssertionError(assembled.stderr)
        cls.assets = {path.name: path.read_bytes() for path in dist.iterdir()}
        cls.assets[DECODER] = repo.decoder.read_bytes()
        cls.bundle = {**cls.assets, COMMIT: f"{SHA}\n".encode()}

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="linux-bundle-")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "incoming" / f"artifacts-{HOST_TARGET}"

    def invoke(self, files, *, extra=(), suffix=b"", digest=None, sha=SHA, version=VERSION):
        archive = self.root / "bundle.tar"
        with tarfile.open(archive, "w") as tar:
            for name, data in files.items():
                if isinstance(data, tarfile.TarInfo):
                    tar.addfile(data)
                else:
                    member = tarfile.TarInfo(name)
                    member.size = len(data)
                    tar.addfile(member, io.BytesIO(data))
            for member in extra:
                tar.addfile(member)
        if suffix:
            with archive.open("ab") as stream:
                stream.write(suffix)
        actual = hashlib.sha256(archive.read_bytes()).hexdigest()
        return run_cli(IMPORTER, ["--archive", str(archive), "--sha", sha, "--version", version,
                                  "--digest", digest or actual, "--out-dir", str(self.out)])

    def reject(self, files, error, **kwargs):
        result = self.invoke(files, **kwargs)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(error, result.stderr)
        self.assertFalse(self.out.exists())

    def test_only_builder_runs_livecheck(self):
        result = self.invoke(self.bundle)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in self.out.iterdir()}, self.assets)
        live = run_cli(VERIFIER, ["--dist-dir", str(self.out), "--target", HOST_TARGET,
                                  "--version", VERSION])
        self.assertNotEqual(live.returncode, 0)
        self.assertIn("staged eukhe reports '0.0.0'", live.stderr)

    def test_dispatch_identity(self):
        self.reject(self.bundle, "bundle SHA-256 mismatch", digest="0" * 64)
        self.reject(self.bundle, "commit mismatch", sha="a" * 40)
        self.reject({**self.bundle, COMMIT: f"{SHA}\nother\n".encode()}, "commit mismatch")
        self.reject(self.bundle, "unexpected", version="1.2.4")
        self.reject(self.bundle, "release version", version="../1.2.3")

    def test_exact_regular_members(self):
        for name in ("../escaped", "nested/manifest.json", "eukhe-extra", PACKAGE):
            with self.subTest(name=name):
                self.reject(self.bundle, "unexpected or duplicate", extra=[tarfile.TarInfo(name)])
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.DIRTYPE, tarfile.FIFOTYPE):
            with self.subTest(kind=kind):
                member = tarfile.TarInfo(DECODER)
                member.type = kind
                if kind in (tarfile.SYMTYPE, tarfile.LNKTYPE):
                    member.linkname = PACKAGE
                self.reject({**self.bundle, DECODER: member}, "not a regular file")
        self.reject({k: v for k, v in self.bundle.items() if k != DECODER}, "missing bundle")
        self.reject(self.bundle, "trailing data", suffix=b"extra")

    def test_manifest_binds_exactly_one_target_and_its_decoder(self):
        for group, field, wrong in (
            ("binaries", "file", "../" + PACKAGE), ("decoders", "file", "/" + DECODER),
            ("binaries", "version", "v1.2.2"), ("binaries", "platform", "linux-arm64"),
            ("binaries", "target", "aarch64-unknown-linux-gnu"),
            ("decoders", "target", "aarch64-unknown-linux-gnu"),
            ("decoders", "buildId", "0" * 40), ("binaries", "executableSha256", "0" * 64),
        ):
            with self.subTest(group=group, field=field):
                manifest = json.loads(self.bundle["manifest.json"])
                manifest[group][0][field] = wrong
                self.reject({**self.bundle, "manifest.json": json.dumps(manifest).encode()}, "manifest.json")
        manifest = json.loads(self.bundle["manifest.json"])
        manifest["decoders"] *= 2
        self.reject({**self.bundle, "manifest.json": json.dumps(manifest).encode()}, "manifest.json")
        raw = self.bundle["manifest.json"].replace(b'{', b'{"version":"v1.2.2",', 1)
        self.reject({**self.bundle, "manifest.json": raw}, "duplicate field")

    def test_checksums_cover_both_assets_and_nothing_else(self):
        sums = self.bundle["SHA256SUMS"]
        for bad in (sums.splitlines(keepends=True)[1], sums + sums,
                    sums.replace(PACKAGE.encode(), b"../" + PACKAGE.encode()),
                    b"0" * 64 + sums[64:]):
            with self.subTest(sums=bad):
                self.reject({**self.bundle, "SHA256SUMS": bad}, "SHA256SUMS")
        # The outer digest is recomputed, but the per-asset digests are stale.
        for name in (PACKAGE, DECODER):
            with self.subTest(name=name):
                self.reject({**self.bundle, name: self.bundle[name] + b"\0"}, "manifest.json")

    def test_package_traversal_rejected_even_with_matching_hashes(self):
        package = io.BytesIO()
        with tarfile.open(fileobj=io.BytesIO(self.bundle[PACKAGE]), mode="r:gz") as original, \
             tarfile.open(fileobj=package, mode="w:gz") as poisoned:
            for member in original:
                poisoned.addfile(member, original.extractfile(member) if member.isfile() else None)
            poisoned.addfile(tarfile.TarInfo("skills/../../escaped"))
        manifest = json.loads(self.bundle["manifest.json"])
        binary = manifest["binaries"][0]
        old = binary["sha256"]
        binary["sha256"] = hashlib.sha256(package.getvalue()).hexdigest()
        sums = self.bundle["SHA256SUMS"].replace(old.encode(), binary["sha256"].encode())
        self.reject({**self.bundle, PACKAGE: package.getvalue(), "SHA256SUMS": sums,
                     "manifest.json": json.dumps(manifest).encode()}, "not a relative in-tree path")


if __name__ == "__main__":
    unittest.main()
