#!/usr/bin/env python3
"""The release-note rule: user-facing areas publish, internal areas do not.

Run: python3 .github/scripts/release/test_release_notes.py
"""

from __future__ import annotations

import importlib.util
import pathlib
import sys

HERE = pathlib.Path(__file__).parent
spec = importlib.util.spec_from_file_location("release_notes", HERE / "release_notes.py")
release_notes = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(release_notes)


def groups(subjects: list[str]) -> dict[str, list[str]]:
    return dict(release_notes.group(subjects))


def test_user_area_publishes() -> None:
    got = groups(["shell: a command names its output file in --help"])
    assert got == {"shell": ["a command names its output file in --help"]}


def test_refactor_area_is_internal() -> None:
    got = groups(["refactor: hoist the shell option table"])
    assert got == {}


def test_internal_areas_are_left_out() -> None:
    for area in (
        "autoresearch",
        "ci",
        "docs",
        "nix",
        "tests",
        "chore",
        "release",
        "runtime",
        "refactor",
    ):
        assert groups([f"{area}: some internal work"]) == {}, area


def test_prefixless_subject_is_left_out() -> None:
    got = groups(["Rearm stream rules after a configured gap"])
    assert got == {}


def test_malformed_area_is_left_out() -> None:
    got = groups(
        [
            "Share ordered stream reads. Characterization: 76 tests passed.",
            "Share natural equality across proof consumers. Proof: full verdict.",
            "Merge origin/main into the erasure branch.",
        ]
    )
    assert got == {}


def test_internal_area_in_multi_area_subject_is_left_out() -> None:
    got = groups(["docs, laws: cite proof/base/ as the directory it is"])
    assert got == {}


def test_multi_area_subject_publishes() -> None:
    got = groups(["daemon, tui: match the wire enums"])
    assert got == {"daemon, tui": ["match the wire enums"]}


def test_areas_keep_log_order_and_member_order() -> None:
    got = groups(["tui: first", "shell: second", "tui: third"])
    # tui is newest (first in the log), keeps its two members in log order.
    assert got == {"tui": ["first", "third"], "shell": ["second"]}


def test_render_names_version_and_says_when_no_change() -> None:
    body = release_notes.render("1.2.3", "abc123", "eukhe-v1.2.2", ["refactor: x"])
    assert "No user-facing change since eukhe-v1.2.2." in body
    assert "## Changes" not in body


def test_render_lists_each_user_change() -> None:
    body = release_notes.render("1.2.3", "abc", None, ["sdk: watch() reports events"])
    assert "- **sdk**: watch() reports events" in body


def test_render_groups_multiple_changes_under_one_area() -> None:
    body = release_notes.render(
        "1.2.3",
        "abc",
        "eukhe-v1.2.2",
        ["tui: first", "models: second", "tui: third"],
    )
    assert "- **tui**:\n  - first\n  - third" in body
    assert "- **models**: second" in body


def main() -> int:
    tests = [v for k, v in sorted(globals().items()) if k.startswith("test_")]
    failed = 0
    for test in tests:
        try:
            test()
        except AssertionError as error:
            failed += 1
            print(f"FAIL {test.__name__}: {error}")
        else:
            print(f"ok   {test.__name__}")
    print(f"{len(tests) - failed}/{len(tests)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())