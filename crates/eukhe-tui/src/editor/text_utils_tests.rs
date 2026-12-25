use super::decode_paste_ctrl_sequences;

#[test]
fn decodes_csi_u_ctrl_letters_to_literal_bytes() {
  // Ctrl+J inside a tmux csi-u paste decodes to LF (TS: cp - 96).
  assert_eq!(decode_paste_ctrl_sequences("\x1b[106;5u"), "\n");
  // Uppercase form decodes the same control byte (cp - 64).
  assert_eq!(decode_paste_ctrl_sequences("\x1b[74;5u"), "\n");
  // Ctrl+I is the tab byte; normalize_text expands it later.
  assert_eq!(decode_paste_ctrl_sequences("\x1b[105;5u"), "\t");
  assert_eq!(decode_paste_ctrl_sequences("\x1b[73;5u"), "\t");
}

#[test]
fn leaves_non_matching_sequences_literal() {
  // A non-ctrl modifier (shift) and out-of-range codepoints stay.
  assert_eq!(decode_paste_ctrl_sequences("\x1b[106;2u"), "\x1b[106;2u");
  assert_eq!(decode_paste_ctrl_sequences("\x1b[13;5u"), "\x1b[13;5u");
  // Incomplete sequences and plain text pass through untouched.
  assert_eq!(decode_paste_ctrl_sequences("a\x1b[1"), "a\x1b[1");
  assert_eq!(decode_paste_ctrl_sequences("plain text"), "plain text");
  // Multi-byte UTF-8 survives byte-wise scanning.
  assert_eq!(decode_paste_ctrl_sequences("héllo"), "héllo");
}

#[test]
fn decodes_only_the_reencoded_ctrl_bytes_in_a_block() {
  // A re-encoded newline inside otherwise-normal paste content.
  let input = "alpha\x1b[106;5ubeta";
  assert_eq!(decode_paste_ctrl_sequences(input), "alpha\nbeta");
}
