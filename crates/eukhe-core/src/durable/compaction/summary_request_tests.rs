use super::*;

fn user(text: &str) -> AgentMessage {
  AgentMessage::User(UserMessage {
    content: UserContent::Text(text.to_string()),
    timestamp: 0,
    rest: serde_json::Map::default(),
  })
}

/// A window above its budget keeps the share of its characters the
/// budget allows (95% of the
/// proportional length, at least 1024), never splitting a character,
/// and says how many it dropped; one within its budget is unchanged.
#[test]
fn an_oversized_window_is_clamped_to_its_budget() {
  let text = "字".repeat(10_000);
  assert_eq!(
    clamp_conversation_to_budget(text.clone(), 10_000, 10_000),
    text
  );
  assert_eq!(
    clamp_conversation_to_budget(text.clone(), 5_000, 10_000),
    format!(
      "{}\n\n[... 5250 more characters truncated]",
      "字".repeat(4_750)
    )
  );
  assert_eq!(
    clamp_conversation_to_budget(text, 1, 10_000),
    format!(
      "{}\n\n[... 8976 more characters truncated]",
      "字".repeat(1_024)
    )
  );
  let pairs = "😀".repeat(1_000);
  assert_eq!(
    clamp_conversation_to_budget(pairs, 1, 1_000),
    format!(
      "{}\n\n[... 976 more characters truncated]",
      "😀".repeat(512)
    )
  );
}

/// Windows split on message boundaries under the budget, counted with
/// the summarizer's tokenizer; a message above it is a window of its
/// own. The input budget is 0.8 of the window less the summary's and
/// the carried summary's reserves, never below the floor.
#[test]
fn summary_windows_fit_their_budget() {
  let tokenizer = Tokenizer::unknown_model();
  let serialized_tokens = |message: &AgentMessage| {
    tokenizer.count_text(&serialize_conversation(std::slice::from_ref(message)))
  };
  let small = || user(&" x".repeat(10));
  let large = user(&" y".repeat(1_000));
  // Two small messages fill the budget exactly; the large one alone
  // is past it.
  let budget = 2 * serialized_tokens(&small());
  assert!(serialized_tokens(&large) > budget);
  let windows = plan_summary_windows(
    vec![small(), small(), large.clone(), small()],
    &tokenizer,
    budget,
  );
  assert_eq!(
    windows,
    vec![vec![small(), small()], vec![large], vec![small()]]
  );
  assert_eq!(summary_input_budget_tokens(1_000_000, 13_107), 770_509);
  assert_eq!(summary_input_budget_tokens(0, 13_107), 130_509);
  assert_eq!(summary_input_budget_tokens(32_000, 13_107), 4_000);
  assert_eq!(min_summary_input_tokens(1_000_000), 16_384);
  assert_eq!(min_summary_input_tokens(4_000), 1_024);
}

/// Summary routing sizes the request with the summarizer model's
/// tokenizer: the system prompt, the request body, and the completion
/// budget.
#[test]
fn summary_routing_counts_with_the_summarizer_tokenizer() {
  let tokenizer = Tokenizer::unknown_model();
  let history = vec![user(&"0123456".repeat(100))];
  let request = build_summarization_request(&history, None, None, None, 1_000);
  let AgentMessage::User(prompt) = &request[0] else {
    panic!("the summarization request is a single user message");
  };
  assert_eq!(
    summary_request_tokens(&tokenizer, &history, &[], false, None, None, None, 1_000),
    tokenizer.count_text(SUMMARIZATION_SYSTEM_PROMPT)
      + tokenizer.count_text(&prompt.content.text())
      + 800
  );
}

#[test]
fn summarization_prompt_shapes() {
  let initial = build_summarization_prompt(None, None);
  assert!(initial.contains("Create a structured context checkpoint summary"));
  assert!(initial.contains("the Python kernel keeps running"));
  let update = build_summarization_prompt(None, Some("old summary"));
  assert!(update.contains("NEW conversation messages to incorporate"));
  let custom = build_summarization_prompt(Some("focus on tests"), None);
  assert!(custom.contains("<user-instructions>\nThe user provided these instructions"));
  assert!(custom.contains("focus on tests"));
}

/// The history request carries the recency anchor after the previous
/// summary (TS #2385), marking the retained tail — not the summarized
/// conversation above — as the current state; a missing anchor adds no
/// block, and the turn-prefix request has no anchor parameter at all.
#[test]
fn summarization_request_carries_the_recent_state_anchor() {
  let request = build_summarization_request(
    std::slice::from_ref(&user("the conversation")),
    None,
    Some("the previous summary"),
    Some("the newest kept-tail text"),
    1_000,
  );
  let AgentMessage::User(prompt) = &request[0] else {
    panic!("the summarization request is a single user message");
  };
  let text = prompt.content.text();
  let previous_end = text.find("</previous-summary>").expect("previous summary");
  let anchor_start = text.find("<recent-state-anchor>").expect("anchor block");
  let anchor_end = text.find("</recent-state-anchor>").expect("anchor close");
  assert!(previous_end < anchor_start && anchor_start < anchor_end);
  assert!(text.contains(
            "<recent-state-anchor>\nNewest assistant message that stays retained below the summary. The conversation to summarize is older than this anchor; the retained messages below are authoritative, so treat this anchor, not the conversation above, as the current state.\n\nthe newest kept-tail text\n</recent-state-anchor>\n\n"
        ));
  // Without an anchor the request carries no anchor block.
  let request = build_summarization_request(
    std::slice::from_ref(&user("the conversation")),
    None,
    Some("the previous summary"),
    None,
    1_000,
  );
  let AgentMessage::User(prompt) = &request[0] else {
    panic!("the summarization request is a single user message");
  };
  assert!(!prompt.content.text().contains("<recent-state-anchor>"));
}

/// The turn-prefix request (TS `generateTurnPrefixSummary`): the
/// serialized prefix under the turn-prefix instruction — never the
/// checkpoint prompt, a previous summary, or the kernel note.
#[test]
fn turn_prefix_request_shape() {
  let messages = vec![user("big turn"), user("more of the turn")];
  let request = build_turn_prefix_request(&messages);
  let AgentMessage::User(user) = &request[0] else {
    panic!("expected user request");
  };
  let text = user.content.text();
  assert!(text.starts_with(
    "<conversation>\n[User]: big turn\n\n[User]: more of the turn\n</conversation>\n\n"
  ));
  assert!(text.contains("This is the PREFIX of a turn that was too large to keep."));
  assert!(text.ends_with("Be concise. Focus on what's needed to understand the kept suffix."));
  assert!(!text.contains("Create a structured context checkpoint summary"));
  assert!(!text.contains("<previous-summary>"));
  assert!(!text.contains("the Python kernel keeps running"));
}

#[test]
fn summarization_request_shape() {
  let messages = vec![user("hello"), user("world")];
  let request = build_summarization_request(
    &messages,
    Some("be brief"),
    None,
    /*recent_state_anchor*/ None,
    1_000,
  );
  match &request[0] {
    AgentMessage::User(user) => {
      let text = user.content.text();
      assert!(text.starts_with("<conversation>\n[User]: hello\n\n[User]: world\n</conversation>"));
      assert!(text.contains("<user-instructions>\nThe user provided these instructions"));
      assert!(text.ends_with("redefining them."));
    }
    _ => panic!("expected user message"),
  }
}

/// The window count covers the exact wire bodies the compaction will
/// issue (TS #2411's `estimateSummaryRequestTokens`): a split turn
/// counts BOTH the history request and the turn-prefix request (each
/// with the shared system prompt and its own completion budget), and
/// the no-history split arm counts only the prefix call.
#[test]
fn summary_window_count_covers_both_split_requests() {
  let tokenizer = Tokenizer::unknown_model();
  let count = |history: &[AgentMessage],
               turn_prefix: &[AgentMessage],
               is_split_turn: bool,
               anchors: [Option<&str>; 3],
               reserve: u64| {
    let [previous, anchor, custom] = anchors;
    summary_request_tokens(
      &tokenizer,
      history,
      turn_prefix,
      is_split_turn,
      previous,
      anchor,
      custom,
      reserve,
    )
  };
  let history = vec![user("some history to summarize")];
  let turn_prefix = vec![user(&"a very long turn prefix ".repeat(2_000))];
  let full = count(&history, &turn_prefix, true, [None; 3], 10_000);
  let history_only = count(&history, &[], false, [None; 3], 10_000);
  let prefix_only = count(&[], &turn_prefix, true, [None; 3], 10_000);
  assert_eq!(full, history_only.max(prefix_only));
  assert!(full > history_only);
  // The previous summary, the recency anchor, and the custom
  // instructions grow the history request, so they grow the count.
  let with_anchors = count(
    &history,
    &[],
    false,
    [
      Some("the previous summary text"),
      Some("the newest kept-tail assistant text"),
      Some("focus on the goal"),
    ],
    10_000,
  );
  assert!(with_anchors > history_only);
  let with_anchor = count(
    &history,
    &[],
    false,
    [None, Some("the newest kept-tail assistant text"), None],
    10_000,
  );
  assert!(with_anchor > history_only);
  // The completion budgets draw on the reserve: a larger reserve
  // grows the count.
  let bigger_reserve = count(&history, &[], false, [None; 3], 100_000);
  assert!(bigger_reserve > history_only);
}

/// CJK text is counted, not guessed at 3.5 characters per token: a
/// history of 200,000 CJK characters, which that guess put at 57,143
/// tokens, is counted past a 128,000-token window.
#[test]
fn a_cjk_history_is_counted_past_the_window_its_estimate_fit() {
  let cjk: String = (0..200_000u32)
    .filter_map(|i| char::from_u32(0x4E00 + (i * 7919 % 0x5200)))
    .collect();
  let required = summary_request_tokens(
    &Tokenizer::unknown_model(),
    &[user(&cjk)],
    &[],
    false,
    None,
    None,
    None,
    1_000,
  );
  assert!(required > 128_000, "{required}");
}
