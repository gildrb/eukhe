# Executable laws

Paths for Bend sources, proofs, the bridge and lock are relative to `verification/`. Run `make` from the repository root.

Laws come first. Rust gathers facts, performs IO and acts on `eukhe_bend::call` or a `Stepper`; never keep a second Rust implementation or a Rust-vs-Bend bridge test. Test the surrounding threads, timers and files through the compiled entry. Each `bend/ffi_<area>.bend` entry follows `bridge/WIRE.md`; byte-level laws tie the actual entry to its model (`*_is_model`, `*_refines`). Use `eukhe_bend::expect_core` only for self-encoded input and a compiled-core inconsistency; propagate `eukhe_bend::Error` from fallible callers.

`LAWS.bend` and `PROOF.bend` import only. `laws/<area>.bend` follows the called module (`ffi_x` counts as `x`); common law helpers in `laws/base.bend`. Fill `def <Area>.<law>` in `proof/<area>/<law>.bend`; shared lemmas in `proof/<area>/base.bend` or `proof/base/`. Past 1,000 lines split by area into a folder. `bend/` holds only code the laws import. See `tools/ci/check_laws_wired.py` for enforced paths. Regenerate core and bindings with `make bend-core`, never hand-edit them; `make bend-core-check` detects drift.

`spec/` is frozen input, not a way to make a proof pass. For an authorized law change, `make lock` proves affected laws and uses the pinned skill and exact `LOCK_FLAGS` in `tools/ci/ci_local.py`. No substitute `--code`, `--spec` or `--freeze` flags. Commit `LAWS.lock` with the changed laws and reached definitions; name every added, changed or removed law in the message. Bump `BEND_SKILL_REV` separately and re-lock there if the format changes. Pins: `tools/ci/toolchain.env`.
