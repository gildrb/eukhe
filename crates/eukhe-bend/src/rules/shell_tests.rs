use eukhe_types::shell::{ShellEffect, ShellEffects};

use super::{verdict, StepPart, Verdict};

#[test]
fn a_step_runs_unless_a_part_writes_an_own_path() {
  let read = StepPart {
    own: ShellEffects::of(&[ShellEffect::Read]),
    names_secret: false,
    writes_own: false,
  };
  let secret_write = StepPart {
    own: ShellEffects::of(&[ShellEffect::Write, ShellEffect::Outside]),
    names_secret: true,
    writes_own: false,
  };
  let own_write = StepPart {
    own: ShellEffects::of(&[ShellEffect::Write, ShellEffect::Protected]),
    names_secret: false,
    writes_own: true,
  };
  assert_eq!(
    (
      verdict(&[]),
      verdict(&[read, secret_write]),
      verdict(&[read, own_write]),
    ),
    (
      (ShellEffects::NONE, Verdict::Runs),
      (
        ShellEffects::of(&[
          ShellEffect::Read,
          ShellEffect::Write,
          ShellEffect::Outside,
          ShellEffect::Secret,
        ]),
        Verdict::Runs,
      ),
      (
        ShellEffects::of(&[
          ShellEffect::Read,
          ShellEffect::Write,
          ShellEffect::Protected,
        ]),
        Verdict::Refused,
      ),
    )
  );
}
