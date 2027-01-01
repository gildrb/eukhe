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

#[test]
fn log_preview_reads_only_the_suffix_and_keeps_the_last_ten_lines() -> anyhow::Result<()> {
  use std::io::{Seek as _, SeekFrom, Write as _};

  let mut log = tempfile::NamedTempFile::new()?;
  log.seek(SeekFrom::Start(1 << 20))?;
  log.write_all(&[b'x'; 4097])?;
  assert_eq!(super::tail(log.path())?, "x".repeat(4096));
  log.write_all(b"\nzero\r\none\r\ntwo\n3\n4\n5\n6\n7\n8\n9\n10")?;
  assert_eq!(
    super::tail(log.path())?,
    "one\ntwo\n3\n4\n5\n6\n7\n8\n9\n10"
  );
  Ok(())
}

#[test]
fn oversize_notes_never_replace_or_masquerade_as_saved_notes() -> anyhow::Result<()> {
  let file = tempfile::NamedTempFile::new()?;
  let path = file.path();
  super::write_state(path, "plan")?;
  assert!(super::write_state(path, &"x".repeat(super::STATE_FILE_BYTES + 1)).is_err());
  assert_eq!(super::read_notes(path)?, "plan");
  file.as_file().set_len(1 << 34)?;
  assert!(super::read_notes(path)
    .unwrap_err()
    .to_string()
    .contains("exceeds"));
  Ok(())
}
