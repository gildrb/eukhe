use super::*;

/// `!command` runs and joins the context; `!!command` runs excluded;
/// a bare `!`/`!!` (whitespace only counts as bare) is inert; other
/// submissions do not route through the shortcut at all.
#[test]
fn parses_the_variants() {
  assert_eq!(
    parse_bash_bang("!echo hi"),
    Some(BashBang::Run(BashShortcut {
      command: "echo hi".to_string(),
      excluded: false
    }))
  );
  assert_eq!(
    parse_bash_bang("!!echo hi"),
    Some(BashBang::Run(BashShortcut {
      command: "echo hi".to_string(),
      excluded: true
    }))
  );
  assert_eq!(parse_bash_bang("!"), Some(BashBang::Bare));
  assert_eq!(parse_bash_bang("!!"), Some(BashBang::Bare));
  assert_eq!(parse_bash_bang("!   "), Some(BashBang::Bare));
  assert_eq!(parse_bash_bang("echo hi"), None);
  assert_eq!(parse_bash_bang("/help"), None);
}

/// A `!!`-prefixed command still parses its own body for a second `!`
/// (the variant is the leading prefix, not the whole text).
#[test]
fn double_bang_keeps_the_command_body() {
  assert_eq!(
    parse_bash_bang("!! !nested"),
    Some(BashBang::Run(BashShortcut {
      command: "!nested".to_string(),
      excluded: true
    }))
  );
}

/// The seed text fences the output, names the fence longer than any
/// backtick run inside the output, and carries the exit-code and
/// truncation suffixes. The fence floor is 3 and it grows past a
/// run only by one (TS `Math.max(3, longest + 1)`).
#[test]
fn seed_text_matches_the_ts_shape() {
  assert_eq!(
    bash_output_to_text("hi", Some(0), None, None),
    "```\nhi\n```"
  );
  let omitted = OmittedOutput {
    bytes: 7,
    lines: 1,
    at: eukhe_types::output::OmittedAt::AfterLine(2),
  };
  assert_eq!(
            bash_output_to_text("``x", Some(2), Some(&omitted), Some("/tmp/spill.log")),
            "```\n``x\n```\n\nCommand exited with code 2\n\n<harness>\n[info] Output bounded. 7 bytes (1 lines) omitted after line 2. Full output: /tmp/spill.log\n</harness>"
        );
  assert_eq!(
    bash_output_to_text("```x", Some(0), None, None),
    "````\n```x\n````"
  );
  assert_eq!(bash_output_to_text("", None, None, None), "(no output)");
}

/// `bash_prompt_info` (TS `getBashPromptInfo`): `!!` outranks `!`,
/// leading whitespace counts toward the hidden prefix, and a typed
/// trailing space makes the prefix one wider.
#[test]
fn bash_prompt_info_matches_the_ts_ladder() {
  assert_eq!(bash_prompt_info("!echo hi"), Some(("! ", 1)));
  assert_eq!(bash_prompt_info("!!echo hi"), Some(("!! ", 2)));
  assert_eq!(bash_prompt_info("! echo hi"), Some(("! ", 2)));
  assert_eq!(bash_prompt_info("!! echo hi"), Some(("!! ", 3)));
  assert_eq!(bash_prompt_info("  !echo"), Some(("! ", 3)));
  assert_eq!(bash_prompt_info("!"), Some(("! ", 1)));
  assert_eq!(bash_prompt_info("echo hi"), None);
  assert_eq!(bash_prompt_info(""), None);
}

/// Tail truncation keeps the last lines within the byte budget.
#[test]
fn tail_truncation_keeps_the_tail() {
  let long = vec!["line"; 3000].join("\n");
  let (kept, truncated) = truncate_tail(&long);
  assert!(truncated);
  assert!(kept.starts_with("line") && kept.lines().count() <= TAIL_MAX_LINES);
  let (same, truncated) = truncate_tail("short");
  assert_eq!(same, "short");
  assert!(!truncated);
}
