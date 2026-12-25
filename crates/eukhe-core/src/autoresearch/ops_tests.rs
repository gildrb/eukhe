use super::{add_idea, set_section, CONSTRAINTS};

#[test]
fn ideas_append_under_their_heading() {
  let notes = add_idea("# Plan\n\nmeasure first\n", "unroll the loop");
  assert_eq!(
    notes,
    "# Plan\n\nmeasure first\n\n## Ideas\n\n- unroll the loop\n"
  );
  assert_eq!(
    add_idea(&notes, "cache the table"),
    "# Plan\n\nmeasure first\n\n## Ideas\n\n- unroll the loop\n- cache the table\n"
  );
}

#[test]
fn a_section_is_replaced_in_place() {
  let notes = "## Constraints\n\n- old\n\n## Ideas\n\n- x\n";
  assert_eq!(
    set_section(notes, CONSTRAINTS, "- new\n"),
    "## Constraints\n\n- new\n\n## Ideas\n\n- x\n"
  );
}
