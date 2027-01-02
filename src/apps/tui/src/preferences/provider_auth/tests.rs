use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn theme() -> Theme {
  crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  )
}

fn anthropic() -> ProviderRow {
  ProviderRow {
    id: "anthropic".to_string(),
    name: "Anthropic".to_string(),
    auth_type: AuthType::Oauth,
    status: None,
    flow: AuthFlow::TerminalFlow,
    configured: false,
    available: false,
    account: None,
  }
}

/// The ported codex subscription row: available, driven through the
/// panel.
fn codex() -> ProviderRow {
  ProviderRow {
    id: "openai-codex".to_string(),
    name: "ChatGPT Plus/Pro (Codex Subscription)".to_string(),
    auth_type: AuthType::Oauth,
    status: None,
    flow: AuthFlow::TerminalFlow,
    configured: false,
    available: true,
    account: None,
  }
}

fn openai() -> ProviderRow {
  ProviderRow {
    id: "openai".to_string(),
    name: "OpenAI".to_string(),
    auth_type: AuthType::ApiKey,
    status: Some(AuthStatusIndicator {
      style: AuthStatusStyle::Success,
      label: "configured".to_string(),
    }),
    flow: AuthFlow::ApiKeyPrompt,
    configured: true,
    available: true,
    account: None,
  }
}

fn linear() -> ProviderRow {
  ProviderRow {
    id: "mcp:linear".to_string(),
    name: "Linear".to_string(),
    auth_type: AuthType::Oauth,
    status: None,
    flow: AuthFlow::TerminalFlow,
    configured: false,
    available: true,
    account: None,
  }
}

/// Left and right over the filter: inert over an empty query (there
/// is nothing to move the caret across), and caret-moving edits with
/// text in it. The row set never changes on either press.
#[test]
fn left_and_right_always_edit_the_search() {
  let mut selector =
    ProviderAuthSelector::new(AuthSelectorKind::Login, vec![anthropic(), linear()]);
  // An empty query: both presses keep it empty and keep every row
  // in the one list.
  assert_eq!(selector.search.value(), "");
  selector.handle_key("right", &kb());
  selector.handle_key("left", &kb());
  assert_eq!(selector.search.value(), "", "the empty filter stays empty");
  assert_eq!(
    selector.filtered.len(),
    2,
    "every row stays in the one list"
  );
  // With text: the keys move the filter caret.
  selector.handle_key("l", &kb());
  selector.handle_key("right", &kb());
  assert_eq!(selector.search.value(), "l");
}

/// A paste in the list filters the providers (the search takes it).
#[test]
fn a_paste_filters_the_provider_list() {
  let mut selector =
    ProviderAuthSelector::new(AuthSelectorKind::Login, vec![openai(), anthropic()]);
  selector.paste("open");
  assert_eq!(selector.search.value(), "open");
  assert_eq!(selector.filtered.len(), 1);
}

/// A paste lands in the API-key prompt (the key reaches the auth
/// field, not the hidden composer behind).
#[test]
fn a_paste_types_into_the_api_key_prompt() {
  let mut selector = ProviderAuthSelector::new(AuthSelectorKind::Login, vec![openai()]);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::None
  );
  selector.paste("sk-secret");
  match selector.handle_key("enter", &kb()) {
    AuthSelectorAction::Login { api_key, .. } => {
      assert_eq!(api_key.as_deref(), Some("sk-secret"));
    }
    other => panic!("expected a login submit, got {other:?}"),
  }
}

#[test]
fn enter_on_an_api_key_row_opens_the_prompt() {
  let mut selector =
    ProviderAuthSelector::new(AuthSelectorKind::Login, vec![openai(), anthropic()]);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::None
  );
  // The prompt is open: typing edits the key, enter submits it.
  selector.handle_key("k", &kb());
  selector.handle_key("e", &kb());
  selector.handle_key("y", &kb());
  match selector.handle_key("enter", &kb()) {
    AuthSelectorAction::Login { api_key, provider } => {
      assert_eq!(api_key.as_deref(), Some("key"));
      assert_eq!(provider.id, "openai");
    }
    other => panic!("expected a login submit, got {other:?}"),
  }
}

#[test]
fn an_empty_prompted_key_answers_the_ts_error() {
  let mut selector = ProviderAuthSelector::new(AuthSelectorKind::Login, vec![openai()]);
  selector.handle_key("enter", &kb());
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::LoginError {
      message: "Failed to save API key for OpenAI: API key cannot be empty.".to_string()
    }
  );
}

#[test]
fn enter_on_a_terminal_flow_row_hands_the_flow_over() {
  let mut selector = ProviderAuthSelector::new(AuthSelectorKind::Login, vec![linear()]);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::Login {
      provider: linear(),
      api_key: None,
    }
  );
}

/// The menu rule: an unavailable row never starts a flow (no
/// after-selection error wall).
#[test]
fn enter_on_an_unavailable_row_is_inert() {
  let mut selector = ProviderAuthSelector::new(AuthSelectorKind::Login, vec![anthropic()]);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::None
  );
  assert_eq!(
    selector.handle_key("ctrl+c", &kb()),
    AuthSelectorAction::Cancel,
    "the cancel keys still close the selector"
  );
}

/// The menu rule's render: an unavailable row is dimmed and carries
/// the "not available" annotation; a signed-in row keeps the TS row
/// shape with its configured status.
#[test]
fn the_panel_marks_unavailable_rows_before_selection() {
  let codex_signed_in = ProviderRow {
    status: Some(AuthStatusIndicator {
      style: AuthStatusStyle::Success,
      label: "configured".to_string(),
    }),
    ..codex()
  };
  let mut selector =
    ProviderAuthSelector::new(AuthSelectorKind::Login, vec![codex_signed_in, anthropic()]);
  let rows = selector.render(&theme(), 80, &kb());
  let plain = |line: &crate::Line| {
    line
      .iter()
      .map(|span| span.content.clone())
      .collect::<String>()
  };
  let text: Vec<String> = rows.iter().map(plain).collect();
  // The signed-in row: the TS row shape with its configured status.
  assert!(text.iter().any(|row| {
    row.contains("ChatGPT Plus/Pro (Codex Subscription) - subscription")
      && row.contains("configured")
      && !row.contains("not available")
  }));
  // The unavailable row: the dimmed primary (a themed span, not a
  // raw one) plus the annotation.
  let unavailable_row = rows
    .iter()
    .find(|line| plain(line).contains("Anthropic - subscription"))
    .expect("the unavailable row renders");
  assert!(
    plain(unavailable_row).contains("not available"),
    "the annotation rides the trailing cluster: {:?}",
    plain(unavailable_row)
  );
  let name_span = unavailable_row
    .iter()
    .find(|span| span.content.contains("Anthropic"))
    .expect("the unavailable primary carries the name");
  assert!(
    name_span.style.fg.is_some(),
    "the unavailable primary is dimmed (themed), not raw"
  );
  // The available row's primary stays raw (no dimming).
  let available_row = rows
    .iter()
    .find(|line| plain(line).contains("ChatGPT Plus/Pro (Codex Subscription) - subscription"))
    .expect("the signed-in row renders");
  let name_span = available_row
    .iter()
    .find(|span| span.content.contains("Codex Subscription"))
    .expect("the available primary carries the name");
  assert!(
    name_span.style.fg.is_none(),
    "the available primary is not dimmed"
  );
}

#[test]
fn the_search_filters_over_name_id_and_type() {
  let mut selector =
    ProviderAuthSelector::new(AuthSelectorKind::Login, vec![openai(), anthropic()]);
  for ch in "linear".chars() {
    selector.handle_key(ch.to_string().as_str(), &kb());
  }
  assert!(selector.filtered.is_empty(), "no provider matches");
  // Clear the query and filter on a real provider's id.
  for _ in 0.."linear".len() {
    selector.handle_key("backspace", &kb());
  }
  for ch in "openai".chars() {
    selector.handle_key(ch.to_string().as_str(), &kb());
  }
  assert_eq!(selector.filtered.len(), 1);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::None,
    "the prompt opens on the api-key row"
  );
}

#[test]
fn enter_on_a_logout_row_removes_the_credential() {
  let mut selector = ProviderAuthSelector::new(AuthSelectorKind::Logout, vec![openai()]);
  assert_eq!(
    selector.handle_key("enter", &kb()),
    AuthSelectorAction::Logout { provider: openai() }
  );
}

/// `/login <provider>`: an API-key row opens its key prompt, a panel
/// row hands its flow over, a provider without a row is refused.
#[test]
fn start_login_runs_the_named_rows_enter() {
  let rows = vec![openai(), codex()];
  let mut api_key = ProviderAuthSelector::new(AuthSelectorKind::Login, rows.clone());
  let mut panel = ProviderAuthSelector::new(AuthSelectorKind::Login, rows.clone());
  let mut unknown = ProviderAuthSelector::new(AuthSelectorKind::Login, rows);
  assert_eq!(
    (
      api_key.start_login("openai"),
      api_key.title(),
      panel.start_login("openai-codex"),
      unknown.start_login("nope"),
    ),
    (
      Some(AuthSelectorAction::None),
      "Login to OpenAI".to_string(),
      Some(AuthSelectorAction::Login {
        provider: codex(),
        api_key: None,
      }),
      None,
    )
  );
}

fn account(identity: &str, limited_until: Option<&str>) -> AccountRow {
  AccountRow {
    identity: identity.to_string(),
    label: identity.to_string(),
    limited_until: limited_until.map(str::to_string),
  }
}

/// The listing: each provider's accounts by place, the session's
/// account marked, a limited account with its reset.
#[test]
fn the_accounts_listing_marks_the_session_and_limits() {
  let providers = vec![
    ProviderAccounts {
      provider: "anthropic".to_string(),
      accounts: vec![
        account("a@x.com [org-1]", None),
        account("bob@y.com [org-2]", Some("14:05")),
      ],
    },
    ProviderAccounts {
      provider: "openai".to_string(),
      accounts: vec![account("key ...123456", None)],
    },
  ];
  let session = std::collections::BTreeMap::from([
    ("anthropic".to_string(), "a@x.com [org-1]".to_string()),
    ("openai-codex".to_string(), "c@z.com".to_string()),
  ]);
  assert_eq!(
    accounts_text(&providers, &session),
    "anthropic\n\
             \x20 1. a@x.com [org-1]     (this session)\n\
             \x20 2. bob@y.com [org-2]   limited until 14:05\n\
             openai\n\
             \x20 1. key ...123456"
  );
}
