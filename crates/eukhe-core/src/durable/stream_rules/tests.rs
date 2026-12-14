use super::*;

fn correction(body: &str) -> Rule {
    Rule::parse(
        &serde_json::json!({
            "name": "prefer-evidence", "condition": "looks fine", "scope": "text",
            "description": "Report evidence", "body": body,
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn repeat_gap_round_trips_as_a_message_count() {
    let rule = |gap| {
        Rule::from_markdown(&format!(
            "---\nname: evidence\nrepeatGap: {gap}\ncondition: guess\n---\nMeasure."
        ))
    };
    let saved = rule("10").unwrap().markdown();
    assert_eq!(Rule::from_markdown(&saved).unwrap().repeat_gap, 10);
    for invalid in ["-1", "null", "true", "1.5"] {
        assert!(rule(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn a_project_override_shadows_the_global_rule_until_removed() {
    let root = tempfile::tempdir().unwrap();
    let agent = root.path().join("agent");
    let cwd = root.path().join("project");
    save(&agent.join("rules"), &correction("Report measurements.")).unwrap();
    let dir = cwd.join(".eukhe/rules");
    let local = save(&dir, &correction("Report timings.")).unwrap();
    fs::write(dir.join("broken.md"), "not a rule").unwrap();
    let bodies = || {
        load(&cwd, &agent)
            .into_iter()
            .map(|rule| rule.body)
            .collect::<Vec<_>>()
    };
    assert_eq!(bodies(), ["Report timings."]);
    fs::remove_file(local).unwrap();
    assert_eq!(bodies(), ["Report measurements."]);
}

#[test]
fn duplicate_creation_and_stale_amendment_preserve_the_newer_rule() {
    let dir = tempfile::tempdir().unwrap();
    let first = correction("Report measurements.");
    let second = correction("Report timings.");
    let path = save(dir.path(), &first).unwrap();
    assert!(save(dir.path(), &second).is_err());
    amend(dir.path(), &second, &first.markdown()).unwrap();
    assert!(amend(dir.path(), &first, &first.markdown()).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), second.markdown());
}

#[test]
fn structural_patterns_match_nodes_not_string_literals() {
    if ast::available() {
        assert!(ast::matches("eval($X)", "src/index.ts", "eval(input);"));
        assert!(!ast::matches(
            "eval($X)",
            "src/index.ts",
            "const s = 'eval(input)';"
        ));
    }
}
