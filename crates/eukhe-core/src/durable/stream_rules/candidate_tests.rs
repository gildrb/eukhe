use super::*;

fn output(scope: &str, path: Option<&str>, content: &str) -> Output {
  Output {
    scope: scope.into(),
    path: path.map(str::to_owned),
    content: content.into(),
  }
}

#[test]
fn fenced_answer_round_trips_escapes_and_keeps_scope_glob_commas() {
  let rule = Rule::parse(r#"Here is {the rule}:
```json
{"name":"  ../No `Eval`! __", "desc":"Avoid \"eval\": }\n---", "cond":["(?i)\\beval\\s*\\(", "debugger"],
 "scope":"tool:edit(*.{js,ts}), tool:write(src/**/*.js)", "body":" Use an API.\r\nNo eval. "}
```
Done"#).unwrap();
  let saved = rule.markdown();
  let loaded = Rule::from_markdown(&saved).unwrap();
  assert_eq!(loaded.name, "no-eval");
  assert_eq!(loaded.description, "Avoid \"eval\": }\n---");
  assert_eq!(loaded.body, "Use an API.\nNo eval.");
  assert_eq!(loaded.markdown(), saved);
  assert!(loaded.matches(&output("tool:edit", Some(r"lib\a.ts"), "EVAL (x)")));
  assert!(loaded.matches(&output("tool:write", Some("./src/sub/a.js"), "debugger")));
  assert!(!loaded.matches(&output("tool:write", Some("lib/a.js"), "debugger")));
  assert!(!loaded.matches(&output("tool:edit", Some("src/a.md"), "eval(x)")));
  assert!(!loaded.matches(&output("tool:edit", None, "eval(x)")));
}

#[test]
fn distinguishes_compile_repair_from_history_repair() {
  let rule = Rule::parse(r#"{"name":"no-eval","description":"x","condition":["\\\\beval\\\\s*\\\\(","\\\\balert\\\\b"],"scope":"text","body":"x"}"#).unwrap();
  assert!(rule.matches(&output("text", None, "eval(x)")));
  let alert = output("text", None, "alert(x)");
  assert!(!rule.matches(&alert));
  let repaired = rule.repaired().unwrap();
  assert!(Rule::from_markdown(&repaired.markdown())
    .unwrap()
    .matches(&alert));
  assert!(repaired.repaired().is_none());
}

#[test]
fn question_prefilter_and_global_globs_gate_the_same_output() {
  let rule = Rule::from_markdown("---\nname: review\nquestion: Is this verified?\ncondition: '(?i)tests? pass(?!ed)'\nglobs: ['src/**/*.rs']\n---\nVerify first.").unwrap();
  assert!(rule.matches(&output("tool:write", Some("src/x.rs"), "Tests pass")));
  assert!(rule
    .regex_trigger(&output("tool:write", Some("src/x.rs"), "Tests pass"))
    .is_none());
  assert!(!rule.matches(&output("tool:write", Some("src/x.rs"), "Tests passed")));
  assert!(!rule.matches(&output("tool:write", Some("lib/x.rs"), "Tests pass")));
  assert!(!rule.matches(&output("text", None, "Tests pass")));
  let semantic = Rule::parse(
    r#"{"name":"123","description":"x","question":"A claim?","scope":"thinking","body":"x"}"#,
  )
  .unwrap();
  let semantic = Rule::from_markdown(&semantic.markdown()).unwrap();
  assert!(semantic.matches(&output("thinking", None, "All fine")));
  assert!(!semantic.matches(&output("text", None, "All fine")));
}

#[test]
fn ast_patterns_are_not_literal_triggers_or_streaming_checks() {
  let rule = Rule::parse(r#"{"name":"no-calls","description":"x","astCondition":"eval($X)","condition":"debugger","scope":"tool:write(*.js), text","body":"x"}"#).unwrap();
  let rule = Rule::from_markdown(&rule.markdown()).unwrap();
  assert!(rule.allows_scope("tool:write"));
  assert!(!rule.allows_scope("tool:edit"));
  assert!(!rule.matches(&output("text", None, "eval($X)")));
  assert!(rule
    .regex_trigger(&output("tool:write", Some("x.js"), "eval(value)"))
    .is_none());
  assert!(rule
    .regex_trigger(&output("tool:write", Some("x.js"), "debugger"))
    .is_some());
  assert!(rule
    .regex_trigger(&output("tool:write", Some("x.md"), "debugger"))
    .is_none());
}

#[test]
fn recommends_an_extension_only_for_a_broad_file_match() {
  let rule = Rule::from_markdown(
    "---\nname: narrow\ncondition: debug\nscope: toolcall\n---\nRemove debug output.",
  )
  .unwrap();
  let write = output("tool:write", Some("x.TS"), "debug");
  assert!(rule.matches(&write));
  assert!(rule
    .scope_feedback(&write)
    .unwrap()
    .contains("tool:write(*.ts)"));
  assert!(rule
    .scope_feedback(&output("tool:bash", None, "debug"))
    .is_none());
}

#[test]
fn rejects_invalid_generated_rules_before_history_matching() {
  let valid = serde_json::json!({"name":"avoid","description":"x","body":"x","scope":"text","condition":"token"});
  for (key, value) in [
    ("name", "../_"),
    ("body", " "),
    ("description", ""),
    ("scope", "tool:"),
    ("scope", ""),
    ("condition", ""),
    ("condition", "["),
  ] {
    let mut fields = valid.clone();
    fields[key] = value.into();
    assert!(Rule::parse(&fields.to_string()).is_err(), "{fields}");
  }
}
