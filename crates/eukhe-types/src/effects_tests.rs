use super::*;

/// The wire form: camelCase fields and kinds, no `resolution` while
/// it stands, `notRun` once corrected so; a ledger written before the
/// cause and the run were kept reads with none.
#[test]
fn an_unknown_effect_round_trips_its_wire_form() {
  let open = serde_json::json!({
      "id": "tool:call-1",
      "kind": "tool",
      "what": "bash: make deploy",
      "at": 1_700_000_000_000.0,
      "cause": "notRepeatSafe",
      "settledRun": 3,
  });
  let effect: UnknownEffect = serde_json::from_value(open.clone()).expect("open effect");
  assert_eq!(
    effect,
    UnknownEffect {
      id: "tool:call-1".to_owned(),
      kind: EffectKind::Tool,
      what: "bash: make deploy".to_owned(),
      at: 1_700_000_000_000.0,
      cause: Some(UnknownCause::NotRepeatSafe),
      settled_run: Some(3),
      resolution: None,
    }
  );
  assert_eq!(serde_json::to_value(&effect).expect("encodes"), open);
  let settled = UnknownEffect {
    resolution: Some(EffectResolution::NotRun),
    ..effect
  };
  assert_eq!(
    serde_json::to_value(&settled).expect("encodes")["resolution"],
    "notRun"
  );
  let older = serde_json::json!({
      "id": "job:7",
      "kind": "job",
      "what": "cargo build",
      "at": 0.0,
  });
  assert_eq!(
    serde_json::from_value::<UnknownEffect>(older).expect("older effect"),
    UnknownEffect {
      id: "job:7".to_owned(),
      kind: EffectKind::Job,
      what: "cargo build".to_owned(),
      at: 0.0,
      cause: None,
      settled_run: None,
      resolution: None,
    }
  );
}

/// The typed words read back as their resolution in any case; any
/// other word is none.
#[test]
fn resolution_words_read_back() {
  for resolution in [EffectResolution::Ran, EffectResolution::NotRun] {
    assert_eq!(
      EffectResolution::from_word(resolution.word()),
      Some(resolution)
    );
  }
  assert_eq!(
    EffectResolution::from_word("NOT-RUN"),
    Some(EffectResolution::NotRun)
  );
  assert_eq!(EffectResolution::from_word("notRun"), None);
}

fn job(cause: Option<UnknownCause>, settled_run: Option<u64>) -> UnknownEffect {
  UnknownEffect {
    id: "job:7".to_owned(),
    kind: EffectKind::Job,
    what: "cargo build".to_owned(),
    at: 0.0,
    cause,
    settled_run,
    resolution: None,
  }
}

#[test]
fn the_line_names_the_effect_and_its_state() {
  let effect = job(None, None);
  assert_eq!(effect.line(), "job:7 job treated-not-run cargo build");
  let ran = UnknownEffect {
    resolution: Some(EffectResolution::Ran),
    ..effect
  };
  assert_eq!(ran.line(), "job:7 job ran cargo build");
}

/// The report line: a tool call by its call, any other step by its
/// kind, then why; a ledger entry with no cause says only the crash.
#[test]
fn the_report_line_says_what_and_why() {
  let call = UnknownEffect {
    id: "tool:c1".to_owned(),
    kind: EffectKind::Tool,
    what: "bash: git push origin main".to_owned(),
    ..job(Some(UnknownCause::NotRepeatSafe), Some(1))
  };
  assert_eq!(
    [
      call.report_line(),
      job(Some(UnknownCause::RunStopped), Some(1)).report_line(),
      job(None, None).report_line(),
    ],
    [
      "- bash: git push origin main (cut by a crash; not safe to repeat)",
      "- background job: cargo build (cut by a crash; its run was stopped)",
      "- background job: cargo build (cut by a crash)",
    ]
  );
}

fn ran(id: &str, command: &str, classes: &[EffectClass], agent: Option<&str>) -> RanEffect {
  RanEffect {
    id: id.to_owned(),
    key: format!("s1:{id}:0"),
    run: 2,
    kind: RanKind::ShellStep,
    command: command.to_owned(),
    classes: classes.to_vec(),
    agent: agent.map(str::to_owned),
    session_id: "s1".into(),
    at_ms: 5,
  }
}

/// The wire form: camelCase fields and classes, no `agent` for the
/// root.
#[test]
fn a_ran_effect_round_trips_its_wire_form() {
  let wire = serde_json::json!({
      "id": "e1",
      "key": "s1:e1:0",
      "run": 2,
      "kind": "shellStep",
      "command": "git push origin main",
      "classes": ["net"],
      "sessionId": "s1",
      "atMs": 5,
  });
  let effect = ran("e1", "git push origin main", &[EffectClass::Net], None);
  assert_eq!(serde_json::to_value(&effect).expect("encodes"), wire);
  assert_eq!(
    serde_json::from_value::<RanEffect>(wire).expect("decodes"),
    effect
  );
}

#[test]
fn the_report_line_names_the_classes_and_the_subagent() {
  assert_eq!(
    ran("e3", "git push origin main", &[EffectClass::Net], None).report_line(),
    "- e3 git push origin main (net)"
  );
  assert_eq!(
    ran(
      "e4",
      "curl -X POST https://x",
      &[EffectClass::Exec, EffectClass::Net],
      Some("fix-tests")
    )
    .report_line(),
    "- e4 curl -X POST https://x (exec+net; subagent fix-tests)"
  );
}

#[test]
fn the_tool_note_names_the_effect() {
  assert_eq!(
    ran("e3", "git push origin main", &[EffectClass::Net], None).tool_note(),
    "[irreversible: e3 git push origin main (net)]"
  );
}

/// One message: the ran section, then the unknown section; a section
/// without entries is left out; nothing when both are empty.
#[test]
fn the_run_report_text_has_a_section_per_list() {
  let push = ran("e1", "git push", &[EffectClass::Net], None);
  let unknown = job(Some(UnknownCause::NotRepeatSafe), Some(2));
  assert_eq!(
    [
      run_report_text(&RunReport::default()),
      run_report_text(&RunReport {
        ran: vec![push.clone()],
        unknown: Vec::new(),
      }),
      run_report_text(&RunReport {
        ran: Vec::new(),
        unknown: vec![unknown.clone()],
      }),
      run_report_text(&RunReport {
        ran: vec![push],
        unknown: vec![unknown],
      }),
    ],
    [
      None,
      Some("Irreversible effects ran this run:\n- e1 git push (net)".to_owned()),
      Some(
        "Unknown after a crash, treated as not run:\n- background job: cargo build \
                     (cut by a crash; not safe to repeat)"
          .to_owned()
      ),
      Some(
        "Irreversible effects ran this run:\n- e1 git push (net)\nUnknown after a \
                     crash, treated as not run:\n- background job: cargo build (cut by a crash; \
                     not safe to repeat)"
          .to_owned()
      ),
    ]
  );
}
/// The notice row: the counts, singular and plural; nothing for an
/// empty report.
#[test]
fn the_run_notice_counts() {
  assert_eq!(
    [
      run_notice_text(0, 0),
      run_notice_text(1, 0),
      run_notice_text(2, 0),
      run_notice_text(0, 1),
      run_notice_text(2, 3),
    ],
    [
      None,
      Some("1 irreversible effect ran this run - /effects lists it".to_owned()),
      Some("2 irreversible effects ran this run - /effects lists them".to_owned()),
      Some("1 step unknown after a crash, treated as not run - /effects lists it".to_owned()),
      Some(
        "2 irreversible effects and 3 unknown steps ran this run - /effects lists \
                     them"
          .to_owned()
      ),
    ]
  );
}

#[test]
fn the_ledger_text_lists_every_effect() {
  let remove = ran(
    "e2",
    "rm -rf /tmp/x",
    &[EffectClass::Write, EffectClass::Outside],
    Some("cleaner"),
  );
  assert_eq!(
    [
      ledger_text(&[]),
      ledger_text(&[ran("e1", "git push", &[EffectClass::Net], None), remove]),
    ],
    [
      "No irreversible effect ran in this session.".to_owned(),
      "Irreversible effects ran in this session:\n- e1 git push (net)\n- e2 rm -rf /tmp/x \
                 (write+outside; subagent cleaner)"
        .to_owned(),
    ]
  );
}

/// A run's report holds the steps it settled, oldest first, and no
/// model request.
#[test]
fn a_run_reports_only_the_steps_it_settled() {
  let request = UnknownEffect {
    id: "request:4:0".to_owned(),
    kind: EffectKind::Request,
    ..job(Some(UnknownCause::NoDedup), Some(2))
  };
  let earlier = UnknownEffect {
    id: "job:1".to_owned(),
    ..job(Some(UnknownCause::NotRepeatSafe), Some(1))
  };
  let first = UnknownEffect {
    id: "job:2".to_owned(),
    ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
  };
  let second = UnknownEffect {
    id: "tool:c3".to_owned(),
    kind: EffectKind::Write,
    ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
  };
  let ledger = [earlier, first.clone(), request, second.clone()];
  assert_eq!(
    treated_not_run(&ledger, 2).cloned().collect::<Vec<_>>(),
    [first, second]
  );
}

#[test]
fn shell_effects_map_to_their_classes() {
  assert_eq!(
    EffectClass::of_shell(ShellEffects::of(&ShellEffect::ALL)),
    EffectClass::ALL[..7].to_vec()
  );
}

/// A multi-line command shows its first non-empty line and the count
/// of the lines that follow; the ledger keeps the full command.
#[test]
fn a_multi_line_command_reports_its_first_non_empty_line() {
  let command = "\nline one is setup\nline two runs the deploy\nline three cleans up";
  let effect = ran("e5", command, &[EffectClass::Exec, EffectClass::Net], None);
  assert_eq!(
    effect.report_line(),
    "- e5 line one is setup ... (+2 more lines) (exec+net)"
  );
  assert_eq!(effect.command, command);
}

/// A first line past the cap is cut at the cap and counted as one
/// more line, alone or with following lines.
#[test]
fn a_long_command_is_cut_at_the_cap() {
  let long = "curl -X POST ".to_owned() + &"a".repeat(120);
  let effect = ran("e6", &long, &[EffectClass::Net], None);
  assert_eq!(
    effect.report_line(),
    format!("- e6 {} ... (+1 more lines) (net)", &long[..100])
  );
  let effect = ran(
    "e7",
    &format!("{long}\necho done"),
    &[EffectClass::Net],
    None,
  );
  assert_eq!(
    effect.tool_note(),
    format!(
      "[irreversible: e7 {} ... (+2 more lines) (net)]",
      &long[..100]
    )
  );
}

/// A short single-line command shows whole, with no suffix.
#[test]
fn a_short_command_reports_whole() {
  let effect = ran("e3", "git push origin main", &[EffectClass::Net], None);
  assert_eq!(effect.report_line(), "- e3 git push origin main (net)");
  assert_eq!(
    effect.tool_note(),
    "[irreversible: e3 git push origin main (net)]"
  );
}
