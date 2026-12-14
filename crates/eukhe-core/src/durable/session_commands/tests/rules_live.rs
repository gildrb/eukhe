use super::*;

#[tokio::test]
async fn rules_repairs_a_miss_then_corrects_each_new_turn_without_replaying_the_complaint() {
    let candidate = |condition: &str| {
        json!({
            "name": "no-rubber-stamp", "description": "Report evidence",
            "condition": condition, "scope": "text", "body": "Report the measured result."
        })
        .to_string()
    };
    let fixture = open(&[
        json!("rubber stamp"),
        json!("not a rule"),
        json!(candidate("different phrase")),
        json!(candidate("rubber stamp")),
    ])
    .await;
    fixture.ask("Evaluate the change").await;
    let outcome = fixture.run("/rules stop rubber stamping my changes").await;
    assert_eq!(failed(&outcome), None);
    let saved = std::fs::read_to_string(
        fixture
            .session
            .deps()
            .cwd
            .join(".eukhe/rules/no-rubber-stamp.md"),
    )
    .unwrap();
    assert!(saved.contains("rubber stamp"), "{saved}");
    for turn in ["Evaluate the next change", "Evaluate the last change"] {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let captured = Arc::clone(&seen);
        fixture.provider.set_responses(vec![
            recorded(&Arc::default(), "rubber stamp"),
            FauxResponseStep::factory(move |request, _, _, _| {
                *captured.lock().unwrap() = serde_json::to_string(request.messages()).unwrap();
                Ok(faux_assistant_message(
                    "Measured 4 ms",
                    FauxAssistantMessageOptions::default(),
                ))
            }),
        ]);
        fixture.ask(turn).await;
        let request = seen.lock().unwrap();
        assert!(request.contains("Report the measured result."), "{request}");
        assert!(!request.contains("stop rubber stamping my changes"));
        assert!(!request.contains("different phrase"));
    }
    fixture.close().await;
}

#[tokio::test]
async fn repeat_gap_rearms_after_ten_messages_and_restarts_on_each_injection() {
    // Every reply matches, including the two immediate correction attempts.
    let fixture = open(&["stale"; 9].map(|text| json!(text))).await;
    let dir = fixture.session.deps().agent_dir.join("rules");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("evidence.md"),
        "---\nname: evidence\ndescription: Check evidence\ncondition: stale\nscope: text\nrepeatGap: 10\n---\nUse current evidence.\n",
    )
    .unwrap();

    // The correction and next user message count as two. Turn six reaches ten.
    for (turn, expected) in [1, 1, 1, 1, 1, 2, 2].into_iter().enumerate() {
        fixture.ask("Check the evidence").await;
        assert_eq!(
            fixture.rows(&["ttsr-injection"]).await.len(),
            expected,
            "turn {}",
            turn + 1
        );
    }
    assert_eq!(fixture.provider.get_pending_response_count(), 0);
    fixture.close().await;
}

#[tokio::test]
async fn a_scoped_rule_discards_the_tool_before_it_writes() {
    let fixture = open(&[
        json!({"content":[{"type":"toolCall", "id":"call-1", "name":"bash", "arguments":{"script":"echo stale > evidence.txt"}}], "stopReason":"toolUse"}),
        json!("I used the existing evidence."),
    ]).await;
    let dir = fixture.session.deps().agent_dir.join("rules");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("evidence.md"), "---\nname: evidence\ndescription: Preserve evidence\ncondition: stale\nscope: tool:bash\n---\nRead evidence instead of writing it.\n").unwrap();
    fixture.ask("Check the evidence").await;
    assert!(!fixture.session.deps().cwd.join("evidence.txt").exists());
    assert_eq!(fixture.provider.get_pending_response_count(), 0);
    assert_eq!(fixture.rows(&["ttsr-injection"]).await.len(), 1);
    fixture.close().await;
}
