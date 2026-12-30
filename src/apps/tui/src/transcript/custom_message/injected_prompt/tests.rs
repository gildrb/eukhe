use super::*;
use crate::preferences::theme::{ColorMode, Theme};
use crate::render::width::str_width;
use crate::transcript::chat::Detail;
use crate::Span;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(row: &Line) -> String {
  row.iter().map(|s| s.content.as_str()).collect()
}

#[test]
fn heartbeat_header_and_schedule_forms() {
  assert_eq!(heartbeat_schedule(Some("every 10m")), "every 10m");
  assert_eq!(heartbeat_schedule(Some("10m")), "every 10m");
  // TS `/^every\s+/i`: case-insensitive with any whitespace run;
  // `every` without whitespace stays part of the expression.
  assert_eq!(heartbeat_schedule(Some("EVERY  10m")), "every 10m");
  assert_eq!(heartbeat_schedule(Some("every10m")), "every every10m");
  assert_eq!(heartbeat_schedule(Some("prompt")), "scheduled");
  assert_eq!(heartbeat_schedule(Some("  ")), "scheduled");
  assert_eq!(heartbeat_schedule(None), "scheduled");
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::Heartbeat {
      schedule: Some("every 10m".to_string()),
    },
    body: Some("nudge".to_string()),
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
  assert_eq!(rows.len(), 2, "{rows:?}");
  assert_eq!(rows[0].len(), 0);
  assert_eq!(flat(&rows[1]).trim_end(), " @ Heartbeat prompt - every 10m");
  assert_eq!(
    rows[1][1],
    Span::styled("@".to_string(), theme().fg_style(ThemeColor::Error))
  );
}

#[test]
fn goal_header_label_and_meta() {
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::Goal {
      kind: Some("continuation".to_string()),
      objective: Some("ship it today".to_string()),
    },
    body: Some("continue".to_string()),
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
  assert_eq!(
    flat(&rows[1]).trim_end(),
    " Goal continuation - ship it today"
  );
  // Budget-limit and objective-update kinds carry their own labels.
  for (kind, label) in [
    ("budget_limit", "Goal budget limit"),
    ("objective_updated", "Goal updated"),
    ("other", "Goal context"),
  ] {
    let row = InjectedPromptRow {
      kind: InjectedPromptKind::Goal {
        kind: Some(kind.to_string()),
        objective: None,
      },
      body: None,
    };
    let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
    assert_eq!(flat(&rows[1]).trim_end(), format!(" {label}"));
  }
  let objective = format!("{} tail", "word ".repeat(15));
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::Goal {
      kind: Some("continuation".to_string()),
      objective: Some(objective),
    },
    body: None,
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 120, true);
  let rendered = flat(&rows[1]);
  let meta = rendered.trim_end();
  assert!(meta.ends_with("..."), "ellipsized meta: {meta:?}");
  let visible: String = meta.trim_end_matches('.').to_string();
  let preview = visible.trim_end();
  assert_eq!(str_width(preview) + 3, 91, "meta {meta:?}");
  // The truncated objective alone stays within the TS budget.
  let prefix = " Goal continuation - ";
  assert_eq!(
    str_width(preview.trim_start_matches(prefix)) + 3,
    70,
    "objective {meta:?}"
  );
}

#[test]
fn python_skills_unavailable_header_shapes() {
  // Collapsed: muted label + dim names (the TS header has no marker
  // glyph); no body.
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::PythonSkillsUnavailable {
      skills: vec!["lookup".to_string(), "edit".to_string()],
    },
    body: Some("[python-skills-unavailable]\n\n...".to_string()),
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 80, true);
  assert_eq!(rows.len(), 2, "{rows:?}");
  assert_eq!(
    flat(&rows[1]).trim_end(),
    " Python skills unavailable - lookup, edit"
  );
  assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Muted));
  assert_eq!(rows[1][2].style, theme().fg_style(ThemeColor::Dim));
  // Expanded: no hint, the full report renders as the body.
  let rows = render_injected_prompt(&row, Detail::All, &theme(), 80, true);
  assert!(rows.len() > 2, "body renders expanded: {rows:?}");
  assert_eq!(
    flat(&rows[1]).trim_end(),
    " Python skills unavailable - lookup, edit"
  );
  // The names truncate to the TS budget (62 columns, `...`).
  let long: Vec<String> = (0..12).map(|i| format!("skill-{i}")).collect();
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::PythonSkillsUnavailable { skills: long },
    body: None,
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 120, true);
  let row_text = flat(&rows[1]);
  let meta = row_text.trim_end();
  let names = meta.trim_start_matches(" Python skills unavailable - ");
  assert_eq!(str_width(names), 62, "names width: {names}");
  assert!(names.ends_with("..."), "ellipsized names: {names}");
  // No skills details: the label alone.
  let row = InjectedPromptRow {
    kind: InjectedPromptKind::PythonSkillsUnavailable { skills: Vec::new() },
    body: None,
  };
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 80, true);
  assert_eq!(flat(&rows[1]).trim_end(), " Python skills unavailable");
}

#[test]
fn kernel_state_labels() {
  for (restored, label) in [
    (true, "Restored Python kernel state"),
    (false, "Started fresh Python kernel"),
  ] {
    let row = InjectedPromptRow {
      kind: InjectedPromptKind::KernelRestored { restored },
      body: None,
    };
    let rows = render_injected_prompt(&row, Detail::All, &theme(), 60, true);
    // Header only, no body even expanded.
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(flat(&rows[1]).trim_end(), format!(" * {label}"));
  }
}

fn continuation(custom_type: &str, content: &str) -> InjectedPromptRow {
  continuation_row(
    &CustomType::parse(custom_type),
    &UserContent::Text(content.to_string()),
  )
  .expect("a continuation on the allow-list")
}

fn texts(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| flat(row).trim_end().to_string())
    .collect()
}

/// Every engine continuation shows as one dim row at the step column:
/// its label, then the body.
#[test]
fn continuations_render_one_dim_labelled_row() {
  for (custom_type, label) in [
    ("director_continuation", "[reminder]"),
    ("autonomous_continuation", "[auto]"),
    ("quota_resume", "[resume]"),
    ("compaction_resume", "[compaction]"),
  ] {
    let row = continuation(custom_type, "Run the tests before you answer.");
    for detail in [Detail::Overview, Detail::Details, Detail::All] {
      let rows = render_injected_prompt(&row, detail, &theme(), 100, true);
      assert_eq!(
        texts(&rows),
        vec![
          String::new(),
          format!("   {label} Run the tests before you answer.")
        ],
        "{custom_type} at {detail:?}"
      );
      assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Dim));
    }
  }
}

/// The default levels show the body's first line (`...` when more
/// follows, cut at the width); `all` shows the whole body. A
/// `<system-reminder>` wrapper never shows.
#[test]
fn a_continuation_shows_its_first_line_until_all() {
  let row = continuation(
    "director_continuation",
    "<system-reminder>Run the tests.\n\nThen report the failures.</system-reminder>",
  );
  assert_eq!(
    row.body.as_deref(),
    Some("Run the tests.\n\nThen report the failures.")
  );
  let rows = render_injected_prompt(&row, Detail::Details, &theme(), 100, false);
  assert_eq!(texts(&rows), vec!["   [reminder] Run the tests. ..."]);
  let rows = render_injected_prompt(&row, Detail::All, &theme(), 100, false);
  assert_eq!(
    texts(&rows),
    vec![
      "   [reminder] Run the tests.",
      "     Then report the failures."
    ]
  );
  // A bracketed header line is the label's twin: the row starts past
  // it. An enclosing tag pair never shows.
  let row = continuation(
    "autonomous_continuation",
    "[autonomous-continuation]\n\nContinue until the tests pass.",
  );
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
  assert_eq!(
    texts(&rows),
    vec!["   [auto] Continue until the tests pass."]
  );
  let row = continuation(
            "quota_resume",
            "<provider_quota_resumed>\nThe usage limit was reset.\nContinue the task.\n</provider_quota_resumed>",
        );
  assert_eq!(
    row.body.as_deref(),
    Some("The usage limit was reset.\nContinue the task.")
  );
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
  assert_eq!(
    texts(&rows),
    vec!["   [resume] The usage limit was reset. ..."]
  );
  let row = continuation(
    "director_continuation",
    "[director: forced call to `lookup`]",
  );
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
  assert_eq!(
    texts(&rows),
    vec!["   [reminder] [director: forced call to `lookup`]"]
  );
  let row = continuation("autonomous_continuation", &"word ".repeat(40));
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 40, false);
  let [cut] = texts(&rows).try_into().expect("one row");
  assert!(cut.starts_with("   [auto] word word"), "{cut:?}");
  assert!(cut.ends_with("..."), "{cut:?}");
  assert!(str_width(&cut) < 40, "{cut:?}");
  let rows = render_injected_prompt(&row, Detail::All, &theme(), 40, false);
  assert!(rows.len() > 1, "{rows:?}");
  assert!(texts(&rows)
    .iter()
    .all(|row| row.starts_with("   ") && str_width(row) < 40));
}

/// Goal prompts, displayed injected prompts and engine bookkeeping are
/// off the allow-list.
#[test]
fn only_the_engine_continuations_are_on_the_allow_list() {
  for custom_type in [
    "goal_prompt",
    "goal_context",
    "heartbeat_prompt",
    "harness_digest",
    "refinement_notice",
    "session_slash_command_result",
    "eukhe.worker_recovery",
  ] {
    assert_eq!(
      continuation_row(
        &CustomType::parse(custom_type),
        &UserContent::Text("body".to_string())
      ),
      None,
      "{custom_type}"
    );
  }
}

fn rule_injection(content: &str, details: &serde_json::Value) -> InjectedPromptRow {
  injected_row(
    &CustomType::parse("ttsr-injection"),
    &UserContent::Text(content.to_string()),
    Some(details),
  )
  .expect("a rule injection row")
}

const TWO_RULES: &str = concat!(
  "<system-interrupt reason=\"rule_violation\" rule=\"no-rubber-stamp\" ",
  "trigger=\"rubber stamp\" where=\"text\">\n",
  "Output interrupted: violated a user-defined rule. Retry the response.\n\n",
  "Name the invariant replacing the branch.\n",
  "</system-interrupt>\n\n",
  "<system-reminder reason=\"rule_violation\" rule=\"evidence\" ",
  "trigger=\"probably\" where=\"tool:write on src/hello.rs\">\n",
  "A rule judge flagged the preceding output.\n\n",
  "Cite the line that proves the claim.\n",
  "</system-reminder>"
);

#[test]
fn rule_injection_parses_each_feedback_block() {
  let row = rule_injection(
    TWO_RULES,
    &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"], "previous": [] }),
  );
  assert_eq!(
            row.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![
                    RuleInjection {
                        rule: "no-rubber-stamp".to_string(),
                        reason: Some(RuleInjectionReason::Interrupted),
                        trigger: Some("rubber stamp".to_string()),
                        location: Some("text".to_string()),
                        body: "Output interrupted: violated a user-defined rule. Retry the response.\n\nName the invariant replacing the branch.".to_string(),
                    },
                    RuleInjection {
                        rule: "evidence".to_string(),
                        reason: Some(RuleInjectionReason::Warning),
                        trigger: Some("probably".to_string()),
                        location: Some("tool:write on src/hello.rs".to_string()),
                        body: "A rule judge flagged the preceding output.\n\nCite the line that proves the claim.".to_string(),
                    },
                ],
            }
        );
}

#[test]
fn rule_injection_headers_show_attribution_and_body_expands_at_all() {
  let row = rule_injection(
    TWO_RULES,
    &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"] }),
  );
  for detail in [Detail::Overview, Detail::Details] {
    let rows = render_injected_prompt(&row, detail, &theme(), 120, false);
    assert_eq!(
      texts(&rows),
      vec![
        "   [rule] no-rubber-stamp - interrupted - where: text - trigger: rubber stamp",
        "   [rule] evidence - warning - where: tool:write on src/hello.rs - trigger: probably",
      ],
      "{detail:?}"
    );
    assert!(texts(&rows)
      .iter()
      .all(|row| !row.contains("Name the invariant")));
  }
  let rows = render_injected_prompt(&row, Detail::All, &theme(), 120, false);
  let rendered = texts(&rows);
  let headers: Vec<&str> = rendered
    .iter()
    .filter(|row| row.starts_with("   [rule] "))
    .map(String::as_str)
    .collect();
  assert_eq!(
    headers,
    [
      "   [rule] no-rubber-stamp - interrupted - where: text - trigger: rubber stamp",
      "   [rule] evidence - warning - where: tool:write on src/hello.rs - trigger: probably",
    ]
  );
  assert!(
    rendered
      .iter()
      .any(|row| row.contains("Name the invariant replacing the branch.")),
    "{rendered:#?}"
  );
  assert!(
    rendered
      .iter()
      .any(|row| row.contains("Cite the line that proves the claim.")),
    "{rendered:#?}"
  );
  assert!(rendered
    .iter()
    .all(|row| { !row.contains("system-interrupt") && !row.contains("system-reminder") }));
  assert!(rendered
    .iter()
    .filter(|row| row.contains("Name the invariant"))
    .all(|row| row.starts_with("   | ")));
}

#[test]
fn rule_injection_narrow_headers_wrap_without_losing_attribution() {
  let row = rule_injection(
    TWO_RULES,
    &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"] }),
  );
  let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 30, false);
  assert!(rows.iter().all(|row| str_width(&flat(row)) <= 30));
  let joined = texts(&rows)
    .join(" ")
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
  assert!(joined.contains("[rule] no-rubber-stamp"), "{joined}");
  assert!(joined.contains("interrupted"), "{joined}");
  assert!(joined.contains("where: text"), "{joined}");
  assert!(joined.contains("trigger: rubber stamp"), "{joined}");
}

#[test]
fn rule_injection_handles_quoted_tags_and_malformed_blocks() {
  let row = rule_injection(
    concat!(
      "</system-interrupt>\n",
      "<system-reminder rule=\"quoted > attr\" trigger=\"a 'b' c\" ",
      "where=\"tool:write on src/hello.rs\">\n",
      "Keep <div>markup</div> and <not-a-rule> literal.\n",
      "</system-reminder>\n",
      "<system-interrupt rule=\"unclosed\">\n",
      "body without closing tag"
    ),
    &serde_json::json!({ "rules": "not-an-array" }),
  );
  assert_eq!(
    row.kind,
    InjectedPromptKind::RuleInjection {
      rules: vec![
        RuleInjection {
          rule: "quoted > attr".to_string(),
          reason: Some(RuleInjectionReason::Warning),
          trigger: Some("a 'b' c".to_string()),
          location: Some("tool:write on src/hello.rs".to_string()),
          body: "Keep <div>markup</div> and <not-a-rule> literal.".to_string(),
        },
        RuleInjection {
          rule: "unclosed".to_string(),
          reason: Some(RuleInjectionReason::Interrupted),
          trigger: None,
          location: None,
          body: "body without closing tag".to_string(),
        },
      ],
    }
  );
}

#[test]
fn rule_injection_names_blocks_from_details_and_falls_back_on_unclosed_tags() {
  let named = rule_injection(
    "<system-reminder>\nbody\n</system-reminder>",
    &serde_json::json!({ "rules": ["named"] }),
  );
  assert_eq!(
    named.kind,
    InjectedPromptKind::RuleInjection {
      rules: vec![RuleInjection {
        rule: "named".to_string(),
        reason: Some(RuleInjectionReason::Warning),
        trigger: None,
        location: None,
        body: "body".to_string(),
      }],
    }
  );
  let lookalike = rule_injection(
    "<system-interrupting>not a block</system-interrupting>",
    &serde_json::json!({}),
  );
  assert_eq!(
    lookalike.kind,
    InjectedPromptKind::RuleInjection {
      rules: vec![RuleInjection {
        rule: String::new(),
        reason: None,
        trigger: None,
        location: None,
        body: "<system-interrupting>not a block</system-interrupting>".to_string(),
      }],
    }
  );
  let unclosed = rule_injection("<system-reminder rule=\"r\"", &serde_json::json!({}));
  assert_eq!(
    unclosed.kind,
    InjectedPromptKind::RuleInjection {
      rules: vec![RuleInjection {
        rule: String::new(),
        reason: None,
        trigger: None,
        location: None,
        body: "<system-reminder rule=\"r\"".to_string(),
      }],
    }
  );
}

#[test]
fn rule_injection_falls_back_to_details_names() {
  let row = rule_injection(
    "plain feedback without tags",
    &serde_json::json!({ "rules": ["from-details"] }),
  );
  assert_eq!(
    row.kind,
    InjectedPromptKind::RuleInjection {
      rules: vec![RuleInjection {
        rule: "from-details".to_string(),
        reason: None,
        trigger: None,
        location: None,
        body: "plain feedback without tags".to_string(),
      }],
    }
  );
  let rows = render_injected_prompt(&row, Detail::All, &theme(), 80, false);
  let rendered = texts(&rows);
  assert_eq!(rendered[0], "   [rule] from-details");
  assert!(rendered
    .iter()
    .any(|row| row.contains("plain feedback without tags")));
}
