#!/usr/bin/env python3
"""Recover a failed publication from its prepared Actions artifact, never a rebuild."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

REPO = "gildrb/eukhe"
URL = f"https://github.com/{REPO}"
WORKFLOW = ".github/workflows/eukhe-release.yml"


def api(path: str):
  return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/{path}"]))


def digest(file: Path) -> str:
  with file.open("rb") as stream:
    return hashlib.file_digest(stream, "sha256").hexdigest()


def check_provenance(run: int, files: dict[str, str], records: list[dict]) -> None:
  # Compare against GitHub's independent attestation records, not another
  # checksum file inside the downloaded artifact. Prepare may be an earlier attempt.
  for record in records:
    payload = record["bundle"]["dsseEnvelope"]["payload"]
    statement = json.loads(base64.b64decode(payload, validate=True))
    details = statement["predicate"]["runDetails"]
    if details["builder"]["id"] != f"{URL}/{WORKFLOW}@refs/heads/main":
      continue
    if not details["metadata"]["invocationId"].startswith(
      f"{URL}/actions/runs/{run}/attempts/"
    ):
      continue
    subjects = statement["subject"]
    if (
      len(subjects) == len(files)
      and {s["name"]: s["digest"]["sha256"] for s in subjects} == files
    ):
      return
  raise ValueError("publication differs from the original run's attested assets")


def missing_assets(draft: dict, files: dict[str, str]) -> set[str]:
  remaining = set(files)
  for asset in draft["assets"]:
    name = asset["name"]
    if (
      name not in remaining
      or asset["state"] != "uploaded"
      or asset["digest"] != f"sha256:{files[name]}"
    ):
      raise ValueError(f"refusing to overwrite unexpected draft asset: {name}")
    remaining.remove(name)
  return remaining


def recover(run: int, root: Path, publish: bool) -> None:
  path = f"actions/runs/{run}"
  info = api(path)
  if (info["path"], info["head_branch"], info["event"], info["conclusion"]) != (
    WORKFLOW,
    "main",
    "workflow_dispatch",
    "failure",
  ):
    raise ValueError("expected a failed main release run")
  jobs = api(f"{path}/jobs")["jobs"]
  if not any(
    j["name"] == "publish"
    and any(
      s["name"] == "Publish release" and s["conclusion"] == "failure"
      for s in j["steps"]
    )
    for j in jobs
  ):
    raise ValueError("not a publication failure; retry only failed jobs instead")
  subprocess.run(
    [
      "gh",
      "run",
      "download",
      str(run),
      "-R",
      REPO,
      "-n",
      "release-publication",
      "-D",
      str(root),
    ],
    check=True,
  )
  identity = json.loads((root / "identity.json").read_bytes())
  pin = root / "release.json"
  release = json.loads(pin.read_bytes())
  tag, sha = identity["tag"], identity["sha"]
  version = release["version"]
  if (
    not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version)
    or tag != f"eukhe-v{version}"
    or tag != release["tag"]
    or not re.fullmatch(r"[a-f0-9]{40}", sha)
    or info["display_title"] != f"Release {sha}"
  ):
    raise ValueError("release identity mismatch")
  assets = [pin, *sorted((root / "release-out").iterdir())]
  files = {p.name: digest(p) for p in assets}
  if len(files) != len(assets):
    raise ValueError("duplicate release asset")
  records = api(f"attestations/sha256:{files['release.json']}")["attestations"]
  check_provenance(run, files, records)
  latest = api("releases/latest")["tag_name"]
  if tuple(map(int, latest.removeprefix("eukhe-v").split("."))) >= tuple(
    map(int, version.split("."))
  ):
    raise ValueError(f"{latest} is already current or newer")
  refs = api(f"git/matching-refs/tags/{tag}")
  existing = next((r for r in refs if r["ref"] == f"refs/tags/{tag}"), None)
  if existing and existing["object"]["sha"] != sha:
    raise ValueError("existing tag names another commit")
  drafts = [r for r in api("releases?per_page=100") if r["tag_name"] == tag]
  notes = root / "notes/release-notes.md"
  if drafts:
    if (
      len(drafts) != 1
      or not drafts[0]["draft"]
      or drafts[0]["prerelease"]
      or drafts[0]["name"] != f"Eukhe v{version}"
      or drafts[0]["body"].strip() != notes.read_text().strip()
    ):
      raise ValueError("unexpected existing release; leaving it untouched")
    missing = missing_assets(drafts[0], files)
  print(f"{tag} at {sha}: {len(files)} verified assets")
  if not publish:
    return
  if not existing:
    subprocess.run(
      [
        "gh",
        "api",
        f"repos/{REPO}/git/refs",
        "-f",
        f"ref=refs/tags/{tag}",
        "-f",
        f"sha={sha}",
      ],
      check=True,
    )
  if drafts:
    if missing:
      subprocess.run(
        [
          "gh",
          "release",
          "upload",
          tag,
          "-R",
          REPO,
          *(str(p) for p in assets if p.name in missing),
        ],
        check=True,
      )
    draft = api(f"releases/{drafts[0]['id']}")
    if not draft["draft"] or draft["tag_name"] != tag or missing_assets(draft, files):
      raise ValueError("draft changed or incomplete after upload")
    subprocess.run(
      [
        "gh",
        "release",
        "edit",
        tag,
        "-R",
        REPO,
        "--verify-tag",
        "--draft=false",
        "--latest",
      ],
      check=True,
    )
  else:
    subprocess.run(
      [
        "gh",
        "release",
        "create",
        tag,
        "-R",
        REPO,
        "--verify-tag",
        "--latest",
        "--title",
        f"Eukhe v{version}",
        "--notes-file",
        str(notes),
        *map(str, assets),
      ],
      check=True,
    )
  # The original publish job verifies remote digests before writing the Nix pin.
  subprocess.run(["gh", "run", "rerun", str(run), "-R", REPO, "--failed"], check=True)


if __name__ == "__main__":
  parser = argparse.ArgumentParser(description=__doc__)
  parser.add_argument("run", type=int)
  parser.add_argument(
    "--publish", action="store_true", help="publish verified files and resume pinning"
  )
  args = parser.parse_args()
  with tempfile.TemporaryDirectory() as tmp:
    recover(args.run, Path(tmp), args.publish)
