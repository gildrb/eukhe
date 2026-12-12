#!/usr/bin/env python3
"""Verify an assembled release tarball (host build) end to end.

The local mirror of the eukhe-release.yml build-job gates:
the archive must contain exactly the designed payload at the tarball root,
checksums must match SHA256SUMS and manifest.json, and the staged binary must
report the release version from a scratch cwd with `EUKHE_PACKAGE_DIR` unset
(the shipped artifact never depends on it).

Usage:
    python3 .github/scripts/release/verify_release.py \
        --dist-dir <dir> --version <x.y.z> --target <triple>
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path, PurePosixPath

# The bundled-catalog gate (same release-scripts directory).
from bundle_catalog import validate_bundled_catalog_dir
# The payload layout, target aliases, and shipped-content policy live with
# the assembler (same release-scripts directory).
from assemble_artifacts import (
    BINARY_NAME,
    TARGET_ALIASES,
    RUNTIME_EXCLUDED_NAMES,
    RUNTIME_EXCLUDED_SUFFIXES,
    STAGED_ENTRIES,
)
from runtime_lock import LockError, read_runtime_lock

# The designed tarball-root payload (STAGED_ENTRIES in assemble_artifacts.py).
# The bundled catalog assets among them must also pass the same validation
# gates the packer enforced at assembly time.
EXPECTED_TOP_LEVEL = set(STAGED_ENTRIES)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    sys.exit(1)


def verify_payload(archive: Path, scratch: Path) -> dict:
    """Check and stage the installed tree without running any of its code."""
    seen = set()
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar:
            name = PurePosixPath(member.name)
            if not name.parts or name.is_absolute() or ".." in name.parts or str(name) != member.name:
                fail(f"tarball entry {member.name!r} is not a relative in-tree path")
            if name in seen:
                fail(f"duplicate tarball entry {member.name!r}")
            seen.add(name)
            root = name.parts[0]
            if root not in EXPECTED_TOP_LEVEL:
                fail(f"unexpected tarball entry {member.name!r}")
            if len(name.parts) == 1 and member.isdir() != (root in {"skills", "rlm"}):
                fail(f"wrong tarball entry type for {root!r}")
            if member.name.startswith(("skills/", "rlm/")) and any(
                part in RUNTIME_EXCLUDED_NAMES or part.endswith(RUNTIME_EXCLUDED_SUFFIXES)
                for part in name.parts
            ):
                fail(f"tarball contains a development cache entry {member.name!r}")
            if member.uid != 0 or member.gid != 0 or member.mtime != 0:
                fail(f"tarball entry {member.name!r} is not deterministic "
                     f"(uid={member.uid} gid={member.gid} mtime={member.mtime})")
            # Only create plain files and directories under the empty scratch
            # root. Never follow links or restore ownership from the archive.
            target = scratch / member.name
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif member.type in (tarfile.REGTYPE, tarfile.AREGTYPE) and not member.issparse():
                target.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as source, target.open("xb") as sink:
                    shutil.copyfileobj(source, sink)
                target.chmod(member.mode & 0o755)
            else:
                fail(f"tarball entry {member.name!r} is not a regular file or directory")
        roots = {str(name) for name in seen if len(name.parts) == 1}
        if roots != EXPECTED_TOP_LEVEL:
            fail(f"tarball top-level entries {sorted(roots)} "
                 f"!= designed payload {sorted(EXPECTED_TOP_LEVEL)}")

    try:
        read_runtime_lock(scratch / "rlm")
    except LockError as error:
        fail(f"kernel runtime lock rejected: {error}")
    binary = scratch / BINARY_NAME
    if not binary.is_file() or not os.access(binary, os.X_OK):
        fail(f"staged {BINARY_NAME} is not executable")
    return validate_bundled_catalog_dir(scratch)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist-dir", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--target", required=True)
    args = parser.parse_args()
    if args.target not in TARGET_ALIASES:
        fail(f"unknown release target {args.target!r} (known: {', '.join(TARGET_ALIASES)})")

    archive_name = (
        f"eukhe-{args.version}-{TARGET_ALIASES[args.target]}.tar.gz"
    )
    archive = args.dist_dir / archive_name
    if not archive.is_file():
        fail(f"archive {archive} not found; run assemble_artifacts.py first")

    with tempfile.TemporaryDirectory(prefix="eukhe-verify-") as tmp:
        scratch = Path(tmp)
        catalog_facts = verify_payload(archive, scratch)
        archive_sha = sha256_file(archive)
        sums_path = args.dist_dir / "SHA256SUMS"
        sums = {
            Path(name.strip()).name: digest.strip()
            for digest, name in
            (line.split(None, 1) for line in sums_path.read_text().splitlines() if line.strip())
        }
        if sums.get(archive_name) != archive_sha:
            fail(f"SHA256SUMS mismatch for {archive_name}")
        manifest = json.loads((args.dist_dir / "manifest.json").read_text())
        entries = {b["file"]: b for b in manifest["binaries"]}
        if archive_name not in entries:
            fail(f"manifest.json has no entry for {archive_name}")
        if entries[archive_name]["sha256"] != archive_sha:
            fail(f"manifest.json sha256 mismatch for {archive_name}")

        # Only the builder runs the staged binary, with EUKHE_PACKAGE_DIR unset.
        binary = scratch / BINARY_NAME
        if entries[archive_name]["executableSha256"] != sha256_file(binary):
            fail("executableSha256 in manifest.json does not match the staged binary")
        env = {k: v for k, v in os.environ.items() if k != "EUKHE_PACKAGE_DIR"}
        run = subprocess.run(
            [str(binary), "--version"],
            capture_output=True, text=True, env=env, cwd=scratch, check=False,
        )
        if run.returncode != 0:
            fail(f"staged eukhe --version failed: {run.stderr.strip()}")
        version_out = run.stdout.strip()
        if version_out != args.version:
            fail(
                f"staged eukhe reports {version_out!r}, "
                f"expected {args.version!r}"
            )

    print(
        f"verified {archive_name}: payload, checksums, manifest, "
        f"catalog assets ({json.dumps(catalog_facts)}), livecheck all OK"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
