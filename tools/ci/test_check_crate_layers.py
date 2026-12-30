#!/usr/bin/env python3
"""Tests of check_crate_layers.py: each rule fails on a graph that breaks it.

Run: python3 tools/ci/test_check_crate_layers.py
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from check_crate_layers import (  # noqa: E402  (the tool under test)
  CRATE_UNIVERSE_FACTS,
  OWNERS,
  bazel_mismatches,
  desktop_mismatches,
  graph_of,
  member_mismatches,
  ownership_mismatches,
  unowned_packages,
  violations,
  workspace_metadata,
)

ROOT = Path(__file__).resolve().parents[2]

LAYERED = {
  "eukhe-types": set(),
  "eukhe-durable": {("eukhe-types", "normal")},
  "eukhe-core": {("eukhe-durable", "normal")},
  "eukhe-daemon": {("eukhe-core", "normal"), ("eukhe-durable", "dev")},
  "eukhe-sdk": {("eukhe-core", "normal")},
  "eukhe-client": {("eukhe-types", "normal")},
  "eukhe-tui": {("eukhe-client", "normal")},
  "eukhe-dashboard": {("eukhe-client", "normal")},
  "eukhe-gateway": {("eukhe-client", "normal"), ("eukhe-tui", "normal")},
  "eukhe-cli": {
    ("eukhe-daemon", "normal"),
    ("eukhe-tui", "normal"),
    ("eukhe-core", "normal"),
  },
}


def with_edges(**extra: set[tuple[str, str]]) -> dict[str, set[tuple[str, str]]]:
  graph = {crate: set(dependencies) for crate, dependencies in LAYERED.items()}
  for crate, dependencies in extra.items():
    graph.setdefault(crate.replace("_", "-"), set()).update(dependencies)
  return graph


MEMBERS = {"eukhe-a": ("0.1.0", "src/apps/a"), "eukhe-b": ("0.1.0", "src/engine/b")}


def metadata_of(members: dict[str, tuple[str, str]]) -> dict:
  return {
    "packages": [
      {
        "name": name,
        "version": version,
        "manifest_path": f"/ws/{path}/Cargo.toml",
      }
      for name, (version, path) in members.items()
    ]
  }


def lock_of(members: dict[str, tuple[str, str]]) -> dict:
  return {
    "facts": {
      CRATE_UNIVERSE_FACTS: {
        "crates": {
          "workspace_members": {
            f"{name} {version}": json.dumps(path)
            for name, (version, path) in members.items()
          }
        }
      }
    }
  }


class LayersTestCase(unittest.TestCase):
  def test_the_layering_passes(self) -> None:
    self.assertEqual(violations(LAYERED), [])

  def test_an_engine_crate_on_a_frontend_fails(self) -> None:
    self.assertEqual(
      violations(with_edges(eukhe_core={("eukhe-tui", "normal")})),
      ["eukhe-core -> eukhe-tui (normal): only a frontend depends on a frontend"],
    )

  def test_an_engine_dev_dependency_on_a_frontend_fails(self) -> None:
    self.assertEqual(
      violations(with_edges(eukhe_daemon={("eukhe-cli", "dev")})),
      ["eukhe-daemon -> eukhe-cli (dev): only a frontend depends on a frontend"],
    )

  def test_the_client_on_a_frontend_fails(self) -> None:
    self.assertEqual(
      violations(with_edges(eukhe_client={("eukhe-gateway", "normal")})),
      ["eukhe-client -> eukhe-gateway (normal): only a frontend depends on a frontend"],
    )

  def test_the_client_linking_the_engine_fails_every_crate_on_it(self) -> None:
    self.assertEqual(
      violations(with_edges(eukhe_client={("eukhe-durable", "normal")})),
      [
        "eukhe-client -> eukhe-durable (normal): no direct storage access",
        "eukhe-client -> eukhe-durable: eukhe-client is on the daemon-wire side; it never links eukhe-durable",
        "eukhe-dashboard -> eukhe-client -> eukhe-durable: eukhe-dashboard is on the daemon-wire side; it never links eukhe-durable",
        "eukhe-gateway -> eukhe-client -> eukhe-durable: eukhe-gateway is on the daemon-wire side; it never links eukhe-durable",
        "eukhe-tui -> eukhe-client -> eukhe-durable: eukhe-tui is on the daemon-wire side; it never links eukhe-durable",
      ],
    )

  def test_a_frontend_linking_the_engine_through_another_crate_fails(self) -> None:
    self.assertEqual(
      violations(with_edges(eukhe_dashboard={("eukhe-sdk", "build")})),
      [
        "eukhe-dashboard -> eukhe-sdk -> eukhe-core -> eukhe-durable: eukhe-dashboard is on the daemon-wire side; it never links eukhe-durable",
        "eukhe-dashboard -> eukhe-sdk -> eukhe-core: eukhe-dashboard is on the daemon-wire side; it never links eukhe-core",
      ],
    )

  def test_a_dependencys_dev_dependency_is_not_linked(self) -> None:
    graph = with_edges(
      eukhe_client={("eukhe-helper", "normal")}, eukhe_helper={("eukhe-core", "dev")}
    )
    self.assertEqual(
      violations(graph),
      ["eukhe-helper -> eukhe-core (dev): only session hosts use core"],
    )

  def test_the_metadata_graph_keeps_workspace_edges_and_kinds(self) -> None:
    metadata = {
      "packages": [
        {
          "name": "eukhe-a",
          "dependencies": [
            {"name": "eukhe-b", "kind": None},
            {"name": "eukhe-b", "kind": "dev"},
            {"name": "serde", "kind": None},
          ],
        },
        {"name": "eukhe-b", "dependencies": [{"name": "eukhe-a", "kind": "build"}]},
      ]
    }
    self.assertEqual(
      graph_of(metadata),
      {
        "eukhe-a": {("eukhe-b", "normal"), ("eukhe-b", "dev")},
        "eukhe-b": {("eukhe-a", "build")},
      },
    )

  def test_platform_owns_host_operations_not_the_wire_types(self) -> None:
    for kind in ("normal", "build", "dev"):
      with self.subTest(kind=kind):
        graph = with_edges(eukhe_types={("eukhe-platform", kind)})
        self.assertIn(f"eukhe-types -> eukhe-platform ({kind})", violations(graph)[0])
    graph = with_edges(
      eukhe_platform={("eukhe-types", "normal")},
      eukhe_bend={("eukhe-platform", "dev")},
    )
    self.assertEqual(violations(graph), [])
    graph["eukhe-bend"].add(("eukhe-platform", "normal"))
    self.assertIn("eukhe-bend -> eukhe-platform (normal)", violations(graph)[0])

  def test_sdk_cannot_bypass_session_operations(self) -> None:
    for kind in ("normal", "build", "dev"):
      with self.subTest(kind=kind):
        graph = with_edges(eukhe_sdk={("eukhe-durable", kind)})
        self.assertEqual(
          violations(graph),
          [f"eukhe-sdk -> eukhe-durable ({kind}): no direct storage access"],
        )

  def test_unlisted_packages_cannot_hide_inside_or_outside_owners(self) -> None:
    with tempfile.TemporaryDirectory() as directory:
      root = Path(directory)
      paths = (
        "crates/legacy/Cargo.toml",
        "src/engine/nested/BUILD",
        "src/protocol/sdk/extra/Cargo.toml",
        "tools/extra/BUILD.bazel",
      )
      for path in paths:
        (root / path).parent.mkdir(parents=True)
        (root / path).touch()
      self.assertEqual(
        unowned_packages(root), [f"{path}: unowned package" for path in paths]
      )

  def test_cli_must_go_through_core_for_desktop(self) -> None:
    graph = with_edges(eukhe_cli={("eukhe-desktop", "normal")})
    self.assertIn("only core can enable desktop", violations(graph)[0])

  def test_engine_cannot_use_the_daemon_wire_client_even_in_tests(self) -> None:
    graph = with_edges(eukhe_core={("eukhe-client", "dev")})
    self.assertIn("only apps use the wire client", violations(graph)[0])

  def test_relocking_a_crate_in_the_wrong_area_cannot_hide_a_move(self) -> None:
    members = {name: ("1", path) for name, path in OWNERS.items()}
    members["eukhe-theme"] = ("1", "src/apps/theme")
    metadata = metadata_of(members)
    for package in metadata["packages"]:
      package["dependencies"] = []
    self.assertEqual(member_mismatches(metadata, Path("/ws"), lock_of(members)), [])
    self.assertEqual(
      ownership_mismatches(metadata, Path("/ws")),
      ["eukhe-theme: expected owner src/protocol/theme, found src/apps/theme"],
    )

  def test_a_registry_namesake_cannot_replace_the_workspace_owner(self) -> None:
    metadata = workspace_metadata(ROOT)
    client = next(p for p in metadata["packages"] if p["name"] == "eukhe-client")
    types = next(d for d in client["dependencies"] if d["name"] == "eukhe-types")
    del types["path"]
    self.assertIn(
      "eukhe-client -> eukhe-types: not the workspace owner",
      ownership_mismatches(metadata, ROOT),
    )

  def test_a_bazel_consumer_cannot_outlive_its_cargo_edge(self) -> None:
    graph = graph_of(workspace_metadata(ROOT))
    graph["eukhe-client"].remove(("eukhe-platform", "normal"))
    problems = bazel_mismatches(ROOT, graph)
    self.assertIn(
      "//src/protocol/client:eukhe_client deps: unexpected //src/runtime/platform:eukhe_platform",
      problems,
    )
    self.assertIn(
      "//src/runtime/platform:eukhe_platform visibility: unexpected //src/protocol/client",
      problems,
    )

  def test_desktop_is_enabled_by_default_but_not_forced_on_embedders(self) -> None:
    metadata = workspace_metadata(ROOT)
    packages = {package["name"]: package for package in metadata["packages"]}
    packages["eukhe-core"]["features"]["default"].remove("desktop")
    sdk = packages["eukhe-sdk"]
    core = next(d for d in sdk["dependencies"] if d["name"] == "eukhe-core")
    core["uses_default_features"] = True
    self.assertEqual(
      desktop_mismatches(metadata),
      [
        "eukhe-core: default desktop feature must enable dep:eukhe-desktop",
        "eukhe-sdk: eukhe-core would force desktop without defaults",
      ],
    )

  def test_this_workspace_passes(self) -> None:
    result = subprocess.run(
      [
        sys.executable,
        str(ROOT / "tools" / "ci" / "check_crate_layers.py"),
        str(ROOT),
      ],
      capture_output=True,
      text=True,
      check=False,
    )
    self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)


class LockMembersTestCase(unittest.TestCase):
  def test_matching_members_pass(self) -> None:
    self.assertEqual(
      member_mismatches(metadata_of(MEMBERS), Path("/ws"), lock_of(MEMBERS)), []
    )

  def test_a_current_entry_cannot_hide_a_second_locked_version(self) -> None:
    lock = lock_of(MEMBERS)
    crates = lock["facts"][CRATE_UNIVERSE_FACTS]["crates"]
    stale = {"eukhe-a 0.0.9": json.dumps("old/a")}
    current = crates["workspace_members"]
    for entries in (stale | current, current | stale):
      crates["workspace_members"] = entries
      with self.subTest(entries=entries):
        self.assertEqual(
          member_mismatches(metadata_of(MEMBERS), Path("/ws"), lock),
          ["eukhe-a 0.0.9: extra in MODULE.bazel.lock workspace_members (old/a)"],
        )

  def test_a_crate_moved_without_a_lock_update_is_a_wrong_path(self) -> None:
    moved = {**MEMBERS, "eukhe-a": ("0.1.0", "src/apps/a-new")}
    self.assertEqual(
      member_mismatches(metadata_of(moved), Path("/ws"), lock_of(MEMBERS)),
      [
        "eukhe-a 0.1.0: wrong path in MODULE.bazel.lock workspace_members: "
        "src/apps/a, workspace has src/apps/a-new"
      ],
    )

  def test_a_workspace_member_absent_from_the_lock_is_missing(self) -> None:
    lock = lock_of(
      {name: member for name, member in MEMBERS.items() if name != "eukhe-b"}
    )
    self.assertEqual(
      member_mismatches(metadata_of(MEMBERS), Path("/ws"), lock),
      [
        "eukhe-b 0.1.0: missing from MODULE.bazel.lock workspace_members (src/engine/b)"
      ],
    )

  def test_a_lock_member_absent_from_the_workspace_is_extra(self) -> None:
    lock = lock_of({**MEMBERS, "eukhe-old": ("0.0.9", "old/place")})
    self.assertEqual(
      member_mismatches(metadata_of(MEMBERS), Path("/ws"), lock),
      ["eukhe-old 0.0.9: extra in MODULE.bazel.lock workspace_members (old/place)"],
    )

  def test_a_stale_lock_version_fails(self) -> None:
    lock = lock_of({**MEMBERS, "eukhe-a": ("0.0.9", "src/apps/a")})
    self.assertEqual(
      member_mismatches(metadata_of(MEMBERS), Path("/ws"), lock),
      ["eukhe-a 0.1.0: MODULE.bazel.lock workspace_members names 0.0.9 at src/apps/a"],
    )

  def test_every_workspace_member_is_bound_to_its_path_in_this_workspace(
    self,
  ) -> None:
    metadata = workspace_metadata(ROOT)
    lock = json.loads((ROOT / "MODULE.bazel.lock").read_text())
    self.assertEqual(member_mismatches(metadata, ROOT, lock), [])
    facts = lock["facts"][CRATE_UNIVERSE_FACTS]["crates"]["workspace_members"]
    stale = {
      "facts": {
        CRATE_UNIVERSE_FACTS: {
          "crates": {
            "workspace_members": {
              member: json.dumps(f"old/{json.loads(path)}")
              for member, path in facts.items()
            }
          }
        }
      }
    }
    self.assertEqual(len(member_mismatches(metadata, ROOT, stale)), len(facts))


if __name__ == "__main__":
  unittest.main(verbosity=2)
