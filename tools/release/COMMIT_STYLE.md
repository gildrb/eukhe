# Commit subjects and release notes

A release names what changed for someone running eukhe, and nothing else.
This page is the rule that makes that true from the commit log alone.

## The subject is the note

`release_notes.py` turns the release's commit subjects straight into the
published notes. There is no second document and no model call: the subject
you write is the sentence a reader sees. Write it for the reader, then the
notes need no editing.

```
shell: a command that writes its output to a file says so in --help
```

reads as "- **shell**: a command that writes its output to a file says so in
--help". Good.

```
refactor: hoist the shell option table
```

does not. It describes the diff, not the reader. Either it belongs to an
internal area (below), or it is the wrong subject.

## Areas

The text before the first `: ` is the area, in lower case: one or more short
labels separated by `, `, each made of letters, digits, `-`, `_`, `/` or `.`.
Areas group the notes and order them by their newest change. Use the area the
change reaches: `shell`, `sdk`, `tui`, `models`, `budget`, `docs`.

A subject that does not begin with such an area and `: ` is left out: merge
commits, prose subjects and prefixless changes publish nothing.

A subject whose area contains any of these labels is left out of the notes:

```
agents autoresearch chore ci ci-fast ci-local clippy comments deny deps docs e2e
laws license make media nix readme refactor release runtime site style test tests
workspace_snapshot
```

Use them for work a reader never sees: a gate change, a test-only change, a
refactor with no behaviour change, a dependency bump, release bookkeeping.

```
refactor: derive each wire word once, in the enum that carries it
```

is internal and says so. It is not published, because it changed nothing a
reader can observe.

## Choosing between them

One question decides it: **can a reader tell the difference after this
change?**

- Yes, and they would care: a named area, written for them.
- Yes, but only another maintainer would: an internal area.
- No: the commit is not finished, or it belongs to the one it serves.

A refactor that unblocks a user-facing change travels with it in the same
release. The refactor itself is an internal subject; the change it enables is
the published one. Do not publish the refactor and leave out the change.

## One release, one reader-facing sentence

Split a change into commits when the work splits. Publish each commit that a
reader can tell about. A single user-facing change expressed across five
commits publishes as five lines unless the last one is the subject that names
the whole:

```
sdk: watch() reports the conversation's events
sdk: watch() survives a supervisor restart
```

reads as two facts, both true and both worth the reader's time. That is the
right split. Two subjects for one fact is not.