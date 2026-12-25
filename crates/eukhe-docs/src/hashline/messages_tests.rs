use super::*;

#[test]
fn test_format_anchored_context() {
  let lines = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
  ];
  // Anchors at line 2 and 8 with a gap between 4 and 6.
  let context = format_anchored_context(&[2, 8], &lines);
  assert_eq!(
    context,
    vec![
      " 1:alpha",
      "*2:bravo",
      " 3:charlie",
      " 4:delta",
      "...",
      " 6:foxtrot",
      " 7:golf",
      "*8:hotel",
      " 9:india",
      " 10:juliet",
    ]
  );

  // Out-of-range anchor ignored.
  let context_oor = format_anchored_context(&[999], &lines);
  assert_eq!(context_oor.len(), 0);
}

#[test]
fn test_invalid_absolute_range_message() {
  let msg = invalid_absolute_range_message(12, 5, 3, AbsoluteRangeOp::Replace, None);
  assert_eq!(
    msg,
    "line 12: Invalid absolute range: start 5, end 3. The value after `.=` is an absolute \
             source line, not a line count or replacement length. For one line use `PUT 5:`. For 3 \
             lines starting at 5, use `PUT 5.=7:`."
  );

  // Cut with register and no block
  let msg_cut = invalid_absolute_range_message(10, 4, 1, AbsoluteRangeOp::Cut, Some("clip"));
  assert_eq!(
    msg_cut,
    "line 10: Invalid absolute range: start 4, end 1. The value after `.=` is an absolute \
             source line, not a line count or replacement length. For one line use `CUT 4 @clip`. \
             For 1 lines starting at 4, use `CUT 4.=4 @clip`."
  );
}

#[test]
fn test_empty_register_paste_warning() {
  // 0 known registers
  let msg_empty = empty_register_paste_warning("temp", &[]);
  assert_eq!(
    msg_empty,
    "`@temp` was empty — no `CUT … @temp` precedes this op in this call and no persisted \
             register has that name — so nothing was pasted."
  );

  // N known registers
  let msg_known = empty_register_paste_warning("temp", &["foo", "bar"]);
  assert_eq!(
    msg_known,
    "`@temp` was empty — no `CUT … @temp` precedes this op in this call and no persisted \
             register has that name — so nothing was pasted. Available registers: `@foo`, `@bar`."
  );
}

#[test]
fn test_unseen_lines_message() {
  // Empty reveal
  let msg_empty = unseen_lines_message(
    "src/foo.ts",
    &[5, 6, 7, 10],
    "AB12",
    &UnseenLinesReveal::default(),
  );
  assert_eq!(
            msg_empty,
            "This edit anchors to lines 5-7, 10 of src/foo.ts that [src/foo.ts#AB12] never displayed \
             (it showed a partial range, a search hit, or a folded summary). Re-read them in full \
             first with a ranged read like `src/foo.ts:5-7,10` — it skips summarization and mints a \
             fresh tag (a plain re-read just re-folds them) — then re-issue the edit."
        );

  // Non-empty reveal, not truncated
  let reveal = UnseenLinesReveal {
    lines: vec![RevealedLine {
      line: 5,
      text: "let x = 1;".to_string(),
    }],
    truncated: false,
  };
  let msg_reveal = unseen_lines_message("src/foo.ts", &[5], "AB12", &reveal);
  assert_eq!(
            msg_reveal,
            "This edit anchors to lines 5 of src/foo.ts that [src/foo.ts#AB12] never displayed (it \
             showed a partial range, a search hit, or a folded summary). Actual file content at \
             those lines:\n  5:let x = 1;\nVerify the content matches what you intend to touch, then \
             re-issue the edit with the same [src/foo.ts#AB12] header — a straight retry now \
             succeeds without a re-read. If the content does NOT match, fix your line numbers."
        );

  // Truncated reveal
  let reveal_trunc = UnseenLinesReveal {
    lines: vec![RevealedLine {
      line: 5,
      text: "let x = 1;".to_string(),
    }],
    truncated: true,
  };
  let msg_trunc = unseen_lines_message("src/foo.ts", &[5, 6], "AB12", &reveal_trunc);
  assert_eq!(
            msg_trunc,
            "This edit anchors to lines 5-6 of src/foo.ts that [src/foo.ts#AB12] never displayed (it \
             showed a partial range, a search hit, or a folded summary). Preview of the actual file \
             content at the first 1 unseen line(s):\n  5:let x = 1;\nThe range exceeds the inline \
             preview cap — re-read the remainder with `src/foo.ts:5-6` before re-issuing the edit."
        );
}

#[test]
fn test_boundary_warnings_and_json_quote() {
  assert_eq!(
            textual_boundary_echo_warning(10, 1, 2),
            "Auto-repaired a replacement boundary echo at line 10: dropped 1 leading and 2 trailing \
             body line(s) already present outside the range. Issue the body as final content for the \
             selected range only."
        );
  assert_eq!(
    json_quote("hello \"world\"\n\t\\"),
    "\"hello \\\"world\\\"\\n\\t\\\\\""
  );
}
