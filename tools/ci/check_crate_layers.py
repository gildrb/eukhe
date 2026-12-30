#!/usr/bin/env python3
"""Check the crate layering of AGENTS.md (Crates) on the workspace manifests.

Dependency rules over every dependency kind (normal, build, dev):

- No crate outside the frontends (`eukhe-tui`, `eukhe-cli`,
  `eukhe-dashboard`, `eukhe-gateway`) depends on a frontend: the engine and
  the client never reach up into a UI.
- The daemon-wire side (`eukhe-client` and the frontends that talk to the
  daemon through it: `eukhe-tui`, `eukhe-dashboard`, `eukhe-gateway`) never
  links the session engine (`eukhe-core`, `eukhe-daemon`, `eukhe-durable`),
  directly or through another workspace crate.

The lock check is offline: the members of `cargo metadata` must be exactly
the crate_universe `workspace_members` facts of MODULE.bazel.lock, at the
same paths, so a moved crate whose lock still names the old path fails.

The graph comes from `cargo metadata --no-deps` (no build, no network).
Prints each violation and exits 1, else prints a summary and exits 0.

Usage (tools/ci/ci_local.py): python3 tools/ci/check_crate_layers.py .

Tests: python3 tools/ci/test_check_crate_layers.py
"""

from __future__ import annotations

import ast
import json
import os
import subprocess
import sys
from pathlib import Path

OWNERS = {
  "eukhe-cli": "src/apps/cli",
  "eukhe-dashboard": "src/apps/dashboard",
  "eukhe-gateway": "src/apps/gateway",
  "eukhe-tui": "src/apps/tui",
  "eukhe-budget": "src/engine/budget",
  "eukhe-core": "src/engine",
  "eukhe-durable": "src/engine/storage",
  "eukhe-tokens": "src/engine/tokens",
  "eukhe-ai": "src/integrations/ai",
  "eukhe-desktop": "src/integrations/desktop",
  "eukhe-jj": "src/integrations/jj",
  "eukhe-models": "src/integrations/models",
  "eukhe-tiny": "src/integrations/tiny",
  "eukhe-tiny-onnx": "src/integrations/tiny-onnx",
  "eukhe-client": "src/protocol/client",
  "eukhe-sdk": "src/protocol/sdk",
  "eukhe-theme": "src/protocol/theme",
  "eukhe-types": "src/protocol/types",
  "eukhe-build-info": "src/runtime/build-info",
  "eukhe-chord": "src/runtime/chord",
  "eukhe-daemon": "src/runtime/daemon",
  "eukhe-docs": "src/runtime/docs",
  "eukhe-platform": "src/runtime/platform",
  "eukhe-shell": "src/runtime/shell",
  "eukhe-bend": "verification/bridge",
}
AREAS = frozenset(path.partition("/")[0] for path in OWNERS.values())
FRONTENDS = frozenset(
  name for name, path in OWNERS.items() if path.startswith("src/apps/")
)
WIRE_SIDE = frozenset({"eukhe-client", "eukhe-tui", "eukhe-dashboard", "eukhe-gateway"})
ENGINE = frozenset({"eukhe-core", "eukhe-daemon", "eukhe-durable"})
SESSION_HOSTS = frozenset({"eukhe-cli", "eukhe-daemon", "eukhe-sdk"})
STORAGE_USERS = frozenset({"eukhe-cli", "eukhe-daemon", "eukhe-core", "eukhe-durable"})
FOUNDATIONS = {
  "eukhe-types": set(),
  "eukhe-theme": set(),
  "eukhe-platform": {"eukhe-types"},
  "eukhe-bend": {"eukhe-types", "eukhe-theme"},
}

CRATE_UNIVERSE_FACTS = "@@rules_rust+//crate_universe:extensions.bzl%crate"

Graph = dict[str, set[tuple[str, str]]]


def graph_of(metadata: dict) -> Graph:
  """The workspace dependency graph of a `cargo metadata` document."""
  members = {package["name"] for package in metadata["packages"]}
  return {
    package["name"]: {
      (dependency["name"], dependency["kind"] or "normal")
      for dependency in package["dependencies"]
      if dependency["name"] in members
    }
    for package in metadata["packages"]
  }


def linked(graph: Graph, crate: str) -> dict[str, list[str]]:
  """Every workspace crate `crate` links, with the path that links it.
  The crate's own dev dependencies count (its tests link them); a
  dependency's dev dependencies do not."""
  paths: dict[str, list[str]] = {}
  frontier = [(name, [crate, name]) for name, _ in sorted(graph.get(crate, set()))]
  while frontier:
    name, path = frontier.pop(0)
    if name in paths or name == crate:
      continue
    paths[name] = path
    frontier.extend(
      (dependency, [*path, dependency])
      for dependency, kind in sorted(graph.get(name, set()))
      if kind != "dev"
    )
  return paths


def violations(graph: Graph) -> list[str]:
  """The layering violations of `graph`, one line each, sorted."""
  found = []
  for crate, dependencies in graph.items():
    for dependency, kind in dependencies:
      if dependency in FRONTENDS and crate not in FRONTENDS:
        found.append(
          f"{crate} -> {dependency} ({kind}): only a frontend depends on a frontend"
        )
      elif crate in FOUNDATIONS and dependency not in FOUNDATIONS[crate]:
        if (crate, dependency, kind) != ("eukhe-bend", "eukhe-platform", "dev"):
          found.append(
            f"{crate} -> {dependency} ({kind}): crosses the foundation boundary"
          )
      elif dependency == "eukhe-desktop" and (crate, kind) != ("eukhe-core", "normal"):
        found.append(f"{crate} -> {dependency} ({kind}): only core can enable desktop")
      elif dependency == "eukhe-client" and crate not in FRONTENDS:
        found.append(f"{crate} -> {dependency} ({kind}): only apps use the wire client")
      elif dependency == "eukhe-daemon" and crate != "eukhe-cli":
        found.append(f"{crate} -> {dependency} ({kind}): only the CLI hosts the daemon")
      elif dependency == "eukhe-core" and crate not in SESSION_HOSTS:
        found.append(f"{crate} -> {dependency} ({kind}): only session hosts use core")
      elif dependency == "eukhe-durable" and crate not in STORAGE_USERS:
        found.append(f"{crate} -> {dependency} ({kind}): no direct storage access")
  for crate in WIRE_SIDE & graph.keys():
    for engine, path in linked(graph, crate).items():
      if engine in ENGINE:
        found.append(
          f"{' -> '.join(path)}: {crate} is on the daemon-wire side; it never links {engine}"
        )
  return sorted(found)


def workspace_metadata(root: Path) -> dict:
  metadata = subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
    cwd=root,
    check=True,
    capture_output=True,
    text=True,
  ).stdout
  return json.loads(metadata)


def workspace_members(metadata: dict, root: Path) -> dict[str, tuple[str, str]]:
  base = root.resolve()
  return {
    package["name"]: (
      package["version"],
      Path(package["manifest_path"]).resolve().relative_to(base).parent.as_posix(),
    )
    for package in metadata["packages"]
  }


def ownership_mismatches(metadata: dict, root: Path) -> list[str]:
  members = workspace_members(metadata, root)
  found = [f"{name}: missing owner {OWNERS[name]}" for name in OWNERS.keys() - members]
  for name, (_, path) in members.items():
    if name not in OWNERS:
      found.append(f"{path}: unassigned workspace package {name}")
    elif OWNERS[name] != path:
      found.append(f"{name}: expected owner {OWNERS[name]}, found {path}")
  base = root.resolve()
  for package in metadata["packages"]:
    for dep in package["dependencies"]:
      name = dep["name"]
      path = dep.get("path")
      if not path and not name.startswith("eukhe-"):
        continue
      if not path or name not in members or Path(path) != base / members[name][1]:
        found.append(f"{package['name']} -> {name}: not the workspace owner")
  return sorted(found)


def desktop_mismatches(metadata: dict) -> list[str]:
  packages = {package["name"]: package for package in metadata["packages"]}
  found = []
  for crate, dependency, feature in (
    ("eukhe-core", "eukhe-desktop", "dep:eukhe-desktop"),
    ("eukhe-sdk", "eukhe-core", "eukhe-core/desktop"),
  ):
    package = packages[crate]
    features = package["features"]
    enabled = "desktop" in features.get("default", [])
    if not enabled or feature not in features.get("desktop", []):
      found.append(f"{crate}: default desktop feature must enable {feature}")
    edges = [d for d in package["dependencies"] if d["name"] == dependency]
    if len(edges) != 1 or edges[0]["kind"] is not None:
      found.append(f"{crate}: expected one normal dependency on {dependency}")
    elif crate == "eukhe-core" and not edges[0]["optional"]:
      found.append(f"{crate}: {dependency} must be optional")
    elif crate == "eukhe-sdk" and (
      edges[0]["uses_default_features"]
      or "desktop" in edges[0]["features"]
      or edges[0]["optional"]
    ):
      found.append(f"{crate}: {dependency} would force desktop without defaults")
  return found


def lock_members(lock: dict) -> dict[str, dict[str, str]]:
  facts = lock.get("facts", {}).get(CRATE_UNIVERSE_FACTS, {})
  members = facts.get("crates", {}).get("workspace_members", {})
  locked = {}
  for member, path in members.items():
    name, version = member.rsplit(" ", 1)
    locked.setdefault(name, {})[version] = json.loads(path)
  return locked


def member_mismatches(metadata: dict, root: Path, lock: dict) -> list[str]:
  expected = workspace_members(metadata, root)
  locked = lock_members(lock)
  found = []
  for name in sorted(expected.keys() - locked.keys()):
    version, path = expected[name]
    found.append(
      f"{name} {version}: missing from MODULE.bazel.lock workspace_members ({path})"
    )
  for name, versions in locked.items():
    for locked_version, locked_path in versions.items():
      if name not in expected or (
        locked_version != expected[name][0] and expected[name][0] in versions
      ):
        found.append(
          f"{name} {locked_version}: extra in MODULE.bazel.lock workspace_members ({locked_path})"
        )
        continue
      version, path = expected[name]
      if locked_path != path:
        found.append(
          f"{name} {version}: wrong path in MODULE.bazel.lock workspace_members: "
          f"{locked_path}, workspace has {path}"
        )
      if locked_version != version:
        found.append(
          f"{name} {version}: MODULE.bazel.lock workspace_members names "
          f"{locked_version} at {path}"
        )
  return sorted(found)


def _rules(path: Path, *names: str):
  tree = ast.parse(path.read_text(), filename=str(path))
  for node in tree.body:
    if not isinstance(node, ast.Expr) or not isinstance(node.value, ast.Call):
      continue
    call = node.value
    if isinstance(call.func, ast.Name) and call.func.id in names:
      if call.args or any(kw.arg is None for kw in call.keywords):
        raise ValueError(f"{path}:{call.lineno}: expected named rule attributes")
      yield call.func.id, {kw.arg: kw.value for kw in call.keywords}


def _labels(rule: dict, attr: str) -> set[str]:
  return set(ast.literal_eval(rule[attr])) if attr in rule else set()


def _differences(owner: str, expected: set[str], actual: set[str]) -> list[str]:
  return [f"{owner}: missing {label}" for label in expected - actual] + [
    f"{owner}: unexpected {label}" for label in actual - expected
  ]


def unowned_packages(root: Path) -> list[str]:
  allowed = {"Cargo.toml", "BUILD.bazel", "tools/build/BUILD.bazel"}
  for owner in OWNERS.values():
    allowed.update((f"{owner}/Cargo.toml", f"{owner}/BUILD.bazel"))
  found = []
  ignored = {".git", ".jj", ".venv", "node_modules", "__pycache__"}
  for directory, dirs, files in os.walk(root, onerror=lambda e: found.append(str(e))):
    dirs[:] = [name for name in dirs if name not in ignored]
    if Path(directory) == root and "target" in dirs:
      dirs.remove("target")
    for manifest in {"Cargo.toml", "BUILD.bazel", "BUILD"}.intersection(files):
      path = (Path(directory) / manifest).relative_to(root).as_posix()
      if path not in allowed:
        found.append(f"{path}: unowned package")
  return sorted(found)


def bazel_mismatches(root: Path, graph: Graph) -> list[str]:
  found = unowned_packages(root)
  groups = {}
  for _, rule in _rules(root / "tools/build/BUILD.bazel", "package_group"):
    name = ast.literal_eval(rule["name"])
    if "includes" in rule:
      found.append(f"//tools/build:{name}: expected explicit consumers")
    groups[f"//tools/build:{name}"] = _labels(rule, "packages")
  internal = AREAS | {"tools", "skills", ".github"}
  embedders = {"public", *(f"-//{area}/..." for area in internal)}
  external = "//tools/build:embedders"
  found.extend(_differences(external, embedders, groups.pop(external, set())))
  sources = {
    label
    for _, rule in _rules(root / "BUILD.bazel", "filegroup")
    if ast.literal_eval(rule["name"]) == "all_crate_sources"
    for label in _labels(rule, "srcs")
  }
  expected = {f"//{path}:source_files" for path in OWNERS.values()}
  found.extend(_differences("//:all_crate_sources", expected, sources))
  labels = {name: f"//{path}:{name.replace('-', '_')}" for name, path in OWNERS.items()}
  consumers = {name: set() for name in graph}
  for crate, dependencies in graph.items():
    for dep, _ in dependencies:
      if dep != crate:
        consumers[dep].add(f"//{OWNERS[crate]}")
  for consumer in consumers["eukhe-sdk"]:
    found.append(f"{consumer}: the SDK is for external embedders")
  for crate, dependencies in graph.items():
    path = root / OWNERS[crate] / "BUILD.bazel"
    label = labels[crate]
    edges = {"normal": set(), "build": set(), "dev": set()}
    for dep, kind in dependencies:
      if dep != crate:
        edges[kind].add(labels[dep])
    if crate == "eukhe-core":
      edges["normal"].discard(labels["eukhe-desktop"])
    libraries = 0
    builds = set()
    for kind, rule in _rules(
      path, "eukhe_rust_library", "eukhe_rust_binary", "eukhe_build_script"
    ):
      deps = _labels(rule, "deps")
      if kind == "eukhe_build_script":
        builds.update(deps)
        continue
      name = ast.literal_eval(rule["name"])
      if kind == "eukhe_rust_binary":
        allowed = edges["normal"] | {f":{crate.replace('-', '_')}"}
        for extra in deps - allowed:
          found.append(f"//{OWNERS[crate]}:{name}: unexpected {extra}")
        continue
      libraries += 1
      if name != crate.replace("-", "_"):
        found.append(f"{label}: wrong library name {name}")
      desktop = "desktop_srcs" in rule and ast.literal_eval(rule["desktop_srcs"])
      if bool(desktop) != (crate == "eukhe-core"):
        found.append(f"{label}: desktop_srcs must belong to core alone")
      elif desktop and not any(path.parent.glob(desktop)):
        found.append(f"{label}: desktop_srcs matches no sources: {desktop}")
      found.extend(_differences(f"{label} deps", edges["normal"], deps))
      dev = _labels(rule, "dev_deps")
      if dev or ("unit_tests" in rule and ast.literal_eval(rule["unit_tests"])):
        found.extend(_differences(f"{label} dev_deps", edges["dev"], dev))
      visible = set()
      for target in _labels(rule, "visibility"):
        if target == "//visibility:private":
          continue
        visible.update(groups.get(target, {target.removesuffix(":__pkg__")}))
      allowed = {external} if crate == "eukhe-sdk" else consumers[crate]
      found.extend(_differences(f"{label} visibility", allowed, visible))
    if libraries != 1:
      found.append(f"{label}: expected one workspace library, found {libraries}")
    found.extend(_differences(f"{label} build deps", edges["build"], builds))
  return sorted(found)


def main() -> int:
  root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(".")
  metadata = workspace_metadata(root)
  graph = graph_of(metadata)
  lock = json.loads((root / "MODULE.bazel.lock").read_text())
  found = violations(graph) + member_mismatches(metadata, root, lock)
  ownership = ownership_mismatches(metadata, root)
  found.extend(ownership)
  if not ownership:
    found.extend(desktop_mismatches(metadata))
    try:
      found.extend(bazel_mismatches(root, graph))
    except (OSError, SyntaxError, ValueError) as error:
      found.append(f"cannot read Bazel workspace declarations: {error}")
  for line in found:
    print(line, file=sys.stderr)
  if found:
    return 1
  print(f"crate layers and bazel crate lock OK ({len(graph)} crates)")
  return 0


if __name__ == "__main__":
  raise SystemExit(main())
