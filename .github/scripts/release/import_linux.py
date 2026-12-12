#!/usr/bin/env python3
"""Import the local Linux x64 build for publication, without running it."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import sys
import tarfile
import tempfile
from pathlib import Path

from assemble_artifacts import BINARY_NAME, TARGET_ALIASES, decoder_facts, sha256_file
from verify_release import verify_payload

TARGET = "x86_64-unknown-linux-gnu"
PLATFORM = TARGET_ALIASES[TARGET]
COMMIT = "release-sha.txt"


def unpack(archive: Path, digest: str, sha: str, dist: Path, assets: set[str]) -> None:
    pending = assets | {COMMIT, "manifest.json", "SHA256SUMS"}
    with archive.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != digest:
            raise ValueError("bundle SHA-256 mismatch")
        source.seek(0)
        with tarfile.open(fileobj=source, mode="r:") as tar:
            for member in tar:
                name = member.name
                if name not in pending:
                    raise ValueError(f"unexpected or duplicate bundle member {name!r}")
                pending.remove(name)
                if member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE) or member.issparse():
                    raise ValueError(f"bundle member {name!r} is not a regular file")
                if member.size < 0 or (name not in assets and member.size > 4096):
                    raise ValueError(f"invalid size for {name!r}")
                with tar.extractfile(member) as data:
                    if name == COMMIT:
                        if data.read() not in (sha.encode(), f"{sha}\n".encode()):
                            raise ValueError("bundle commit mismatch")
                    else:
                        with (dist / name).open("xb") as sink:
                            shutil.copyfileobj(data, sink)
            if pending:
                raise ValueError(f"missing bundle members: {sorted(pending)}")
            # tarfile stops at the first end marker, even for concatenated tars.
            source.seek(tar.offset)
            if source.read(1024) != bytes(1024) or any(
                chunk.strip(b"\0") for chunk in iter(lambda: source.read(65536), b"")
            ):
                raise ValueError("invalid bundle end marker or trailing data")


def unique_fields(pairs: list[tuple[str, object]]) -> dict:
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate field in manifest.json")
    return fields


def import_linux(archive: Path, sha: str, version: str, digest: str, out_dir: Path) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("expected a full commit SHA")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("expected a release version X.Y.Z")
    stem = f"eukhe-{version}-{PLATFORM}"
    out_dir.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out_dir.parent, prefix="eukhe-import-") as tmp:
        dist = Path(tmp) / "dist"
        dist.mkdir()
        package = dist / f"{stem}.tar.gz"
        decoder = dist / f"{stem}.debug.gz"
        unpack(archive, digest, sha, dist, {package.name, decoder.name})

        # Reconstruct the one-target manifest from the artifacts. No path is
        # ever taken from the incoming manifest or checksum file.
        scratch = Path(tmp) / "payload"
        scratch.mkdir()
        verify_payload(package, scratch)
        debug = decoder_facts(argparse.Namespace(
            version=version, target=TARGET, binary=scratch / BINARY_NAME, decoder=decoder,
        ))
        binary = {
            "version": f"v{version}", "platform": PLATFORM, "target": TARGET,
            "file": package.name, "sha256": sha256_file(package),
            "executableSha256": debug["executableSha256"],
        }
        expected = {"version": f"v{version}", "binaries": [binary], "decoders": [debug]}
        manifest = json.loads((dist / "manifest.json").read_text(encoding="utf-8"),
                              object_pairs_hook=unique_fields)
        if manifest != expected:
            raise ValueError("manifest.json does not match the Linux x64 release")
        sums = "".join(f"{row['sha256']}  {row['file']}\n" for row in (debug, binary))
        if (dist / "SHA256SUMS").read_bytes() != sums.encode():
            raise ValueError("SHA256SUMS does not match the Linux x64 release")
        dist.rename(out_dir)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--digest", required=True)
    parser.add_argument("--out-dir", required=True, type=Path)
    args = parser.parse_args()
    try:
        import_linux(args.archive, args.sha, args.version, args.digest, args.out_dir)
    except (OSError, EOFError, ValueError, tarfile.TarError) as error:
        sys.exit(f"Linux import failed: {error}")


if __name__ == "__main__":
    main()
