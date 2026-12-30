use super::*;
use crate::input::keybindings::KeybindingsManager;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn sink() -> crate::input::clipboard::OscSink {
  crate::input::clipboard::OscSink::Buffer(Vec::new())
}

fn theme() -> Theme {
  Theme::builtin("forge", crate::preferences::theme::ColorMode::TrueColor)
}

const TALL: usize = 500;

fn frame_text(panel: &mut AuthPanel) -> Vec<String> {
  raw_frame_text(panel)
    .iter()
    .map(|row| crate::render::hyperlinks::strip_osc8_content(row))
    .collect()
}

fn raw_frame_text(panel: &mut AuthPanel) -> Vec<String> {
  panel
    .render(&theme(), 90, TALL, &kb())
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

fn mount_paste() -> (AuthPanel, oneshot::Receiver<Option<String>>) {
  mount_paste_tone(PastePromptTone::Muted)
}

fn mount_paste_tone(tone: PastePromptTone) -> (AuthPanel, oneshot::Receiver<Option<String>>) {
  let mut panel = AuthPanel::new("Login to Anthropic");
  let (reply, answer) = oneshot::channel();
  panel.mount_paste(
    "Paste an API key below:",
    tone,
    PasteStyle::Visible,
    false,
    reply,
  );
  (panel, answer)
}

#[test]
fn the_paste_prompt_submits_the_typed_value() {
  let (mut panel, mut answer) = mount_paste();
  let rows = frame_text(&mut panel);
  assert!(rows
    .iter()
    .any(|row| row.contains("Paste an API key below:")));
  let field = rows
    .iter()
    .position(|row| row.contains("Paste value"))
    .expect("the plain field row");
  assert!(
    rows[field].starts_with(" > "),
    "the field keeps its `> ` prompt: {rows:?}"
  );
  let rules = rows
    .iter()
    .filter(|row| !row.is_empty() && row.chars().all(|c| c == '-'))
    .count();
  assert_eq!(
    rules, 1,
    "the session panel's top rule alone rides; the field adds none: {rows:?}"
  );
  assert!(
    rows[0].chars().all(|c| c == '-'),
    "the rule opens the panel"
  );
  assert!(rows
    .iter()
    .any(|row| row.contains("Enter submit  Esc cancel")));
  for character in "  sk-live  ".chars() {
    panel.handle_key(character.to_string().as_str(), &kb(), &mut sink());
  }
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(Some("sk-live".to_string())));
}

#[test]
fn escape_on_the_paste_prompt_cancels_the_flow() {
  let (mut panel, mut answer) = mount_paste();
  panel.handle_key("escape", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(None));
}

#[test]
fn an_empty_paste_submit_shows_the_notice_only_on_the_token_panel() {
  let mut panel = AuthPanel::new("Connect GitHub");
  let (reply, mut answer) = oneshot::channel();
  panel.mount_paste(
    "Paste the token for github:",
    PastePromptTone::Text,
    PasteStyle::Masked,
    false,
    reply,
  );
  panel.handle_key("enter", &kb(), &mut sink());
  let rows = frame_text(&mut panel);
  assert!(rows
    .iter()
    .any(|row| row.contains("The value cannot be empty.")));
  assert!(answer.try_recv().is_err(), "nothing answered");
  panel.handle_key("k", &kb(), &mut sink());
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(Some("k".to_string())));

  let (mut panel, mut answer) = mount_paste();
  panel.handle_key("enter", &kb(), &mut sink());
  let rows = frame_text(&mut panel);
  assert!(
    !rows
      .iter()
      .any(|row| row.contains("The value cannot be empty.")),
    "the login dialog waits silently: {rows:?}"
  );
  assert!(answer.try_recv().is_err(), "nothing answered");
}

#[test]
fn cancel_runs_through_the_effective_binding() {
  let (mut panel, mut answer) = mount_paste();
  panel.handle_key("ctrl+c", &kb(), &mut sink());
  assert_eq!(
    answer.try_recv(),
    Ok(None),
    "ctrl+c cancels through the stock binding"
  );
  let mut cfg = crate::input::keybindings::KeybindingsConfig::new();
  cfg.insert("tui.select.cancel".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let (mut panel, mut answer) = mount_paste();
  panel.handle_key("ctrl+c", &kb, &mut sink());
  assert!(
    answer.try_recv().is_err(),
    "an emptied cancel binding takes ctrl+c with it"
  );
  let mut cfg = crate::input::keybindings::KeybindingsConfig::new();
  cfg.insert("tui.select.cancel".to_string(), vec!["ctrl+q".to_string()]);
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let (mut panel, mut answer) = mount_paste();
  panel.handle_key("ctrl+c", &kb, &mut sink());
  assert!(answer.try_recv().is_err(), "the default key went inert");
  panel.handle_key("ctrl+q", &kb, &mut sink());
  assert_eq!(answer.try_recv(), Ok(None), "the rebound key cancels");
}

#[test]
fn an_allow_empty_paste_prompt_submits_the_blank_answer() {
  let mut panel = AuthPanel::new("Login to GitHub Copilot");
  let (reply, mut answer) = oneshot::channel();
  panel.mount_paste(
    "GitHub Enterprise URL/domain (blank for github.com)",
    PastePromptTone::Text,
    PasteStyle::Visible,
    true,
    reply,
  );
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(Some(String::new())));
  let rows = frame_text(&mut panel);
  assert!(
    !rows
      .iter()
      .any(|row| row.contains("The value cannot be empty.")),
    "the blank entry is a valid answer, not a notice"
  );
}

#[test]
fn the_masked_field_renders_bullets_never_the_secret() {
  let mut panel = AuthPanel::new("Connect GitHub");
  panel.mount_paste(
    "Paste the token for github:",
    PastePromptTone::Text,
    PasteStyle::Masked,
    false,
    oneshot::channel().0,
  );
  for character in "ghp_secretvalue".chars() {
    panel.handle_key(character.to_string().as_str(), &kb(), &mut sink());
  }
  let rows = frame_text(&mut panel);
  let joined = rows.join("\n");
  assert!(
    !joined.contains("ghp_secretvalue"),
    "the secret never renders: {joined:?}"
  );
  assert!(joined.contains("***"), "bullets render");
}

#[tokio::test]
async fn a_dropped_prompt_reply_cancels_the_flow() {
  let (tx, rx) = mpsc::unbounded_channel();
  drop(rx);
  let handle = AuthPanelHandle::new(tx);
  assert_eq!(
    handle
      .paste_prompt("Paste a key:", PastePromptTone::Muted, PasteStyle::Visible)
      .await,
    None
  );
}

#[test]
fn a_paste_payload_lands_in_the_mounted_field() {
  let (mut panel, mut answer) = mount_paste();
  panel.handle_paste("  sk-pasted-key  ");
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(Some("sk-pasted-key".to_string())));
}

#[test]
fn provider_text_is_scrubbed_never_a_terminal_sequence() {
  let mut panel = AuthPanel::new("Login to \u{1b}]8;;https://evil.example\u{7}Evil");
  panel.push_progress("Loading\u{1b}[2J teams...");
  panel.show_auth_url(
    "https://a.example/\u{1b}]8;;https://evil.example\u{7}link\u{1b}\\\u{1b}]8;;\u{1b}\\"
      .to_string(),
    Some("Open\r\nhttps://evil".to_string()),
  );
  let rows = raw_frame_text(&mut panel);
  let joined = rows.join("\n");
  assert!(
    !joined.contains("\u{1b}]8;;https://evil.example"),
    "the escape never renders: {joined:?}"
  );
  assert!(
    !joined.contains("\u{1b}[2J"),
    "the clear never renders: {joined:?}"
  );
  let scrubbed = "https://a.example/ ]8;;https://evil.example link \\ ]8;; \\";
  let unlinked = joined
    .replace(&crate::render::hyperlinks::osc8_open(scrubbed), "")
    .replace(crate::render::hyperlinks::OSC8_CLOSE, "");
  assert!(!unlinked.contains('\u{1b}'), "{joined:?}");
}

#[test]
fn multi_line_code_instructions_stay_provider_text() {
  assert_eq!(
    verification_code("Code: 4242-9911"),
    Some("4242-9911".to_string())
  );
  assert_eq!(
    verification_code("Code: 4242-9911\nMore instructions follow."),
    None,
    "the TS single-line regex matches no code over a newline"
  );
  assert_eq!(verification_code("code: a\r\nb"), None);
  let mut panel = AuthPanel::new("Login to Linear");
  panel.show_auth_url(
    "https://fixture.example/authorize".to_string(),
    Some("Code: 4242-9911\nMore instructions follow.".to_string()),
  );
  let rows = frame_text(&mut panel);
  assert!(
    !rows.iter().any(|row| row.contains("Verification code")),
    "no code block over a multi-line payload: {rows:?}"
  );
  assert!(
    rows.iter().any(|row| row.contains("Code: 4242-9911")),
    "the whole instructions render as provider text: {rows:?}"
  );
}

#[test]
fn escape_on_a_url_screen_marks_the_flow_cancelled() {
  let mut panel = AuthPanel::new("Login to Linear");
  let handle = AuthPanelHandle::new(mpsc::unbounded_channel().0);
  let cancel = handle.cancel_signal();
  panel.set_cancel_signal(cancel.clone());
  panel.show_auth_url("https://fixture.example/authorize".to_string(), None);
  assert!(
    !cancel.cancelled(),
    "the flow starts live: the URL screen alone cancels nothing"
  );
  panel.handle_key("escape", &kb(), &mut sink());
  assert!(
    cancel.cancelled(),
    "Esc on the URL screen ends the running login (TS the dialog's abort)"
  );
}

#[test]
fn the_copy_binding_copies_the_mounted_url_into_the_actions_row() {
  let mut panel = AuthPanel::new("Login to Linear");
  panel.show_auth_url("https://fixture.example/authorize".to_string(), None);
  panel.handle_key("c", &kb(), &mut sink());
  let rows = frame_text(&mut panel);
  assert!(
    rows.iter().any(|row| row.contains("Copied sign-in link")
      || row.contains("Sign-in link sent to terminal clipboard (unconfirmed)")
      || row.contains("Failed to copy sign-in link")),
    "the copy outcome rides the actions row: {rows:?}"
  );
  let (mut panel, mut _answer) = mount_paste();
  panel.handle_key("c", &kb(), &mut sink());
  let rows = frame_text(&mut panel);
  assert!(
    !rows.iter().any(|row| row.contains("Copied sign-in link")),
    "no URL means no copy: {rows:?}"
  );
  let field = rows
    .iter()
    .find(|row| row.contains("Paste value") || row.contains('c'))
    .expect("the field row");
  assert!(
    field.contains('c'),
    "the plain key typed into the field: {rows:?}"
  );
}

const LONG_URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A53692%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile+user%3Ainference+user%3Asessions%3Aclaude_code+user%3Amcp_servers+user%3Afile_upload&code_challenge=2ZtUUrbP2cPZ5Qq9Wv0zR0lQe3Wr6Pz2l0qJ7mZz3sY&code_challenge_method=S256&state=lN0oQb8Qy3xI9i0bq3Vw5yN1tHk2cJ8rQ0aZ7eL4sXw";

#[test]
fn every_wrapped_piece_links_the_full_url() {
  for gate in [Some(true), Some(false)] {
    crate::render::hyperlinks::set_hyperlinks_override(gate);
    let mut panel = AuthPanel::new("Login to Anthropic (Claude Pro/Max)");
    panel.show_auth_url(LONG_URL.to_string(), None);
    let lines = panel.render(&theme(), 100, 30, &kb());
    crate::render::hyperlinks::set_hyperlinks_override(None);
    let ranges = crate::render::hyperlinks::frame_link_ranges(&lines);
    assert!(ranges.len() > 1, "the URL wraps ({gate:?}): {ranges:?}");
    assert!(
      ranges.iter().all(|range| range.url == LONG_URL),
      "{gate:?}: {ranges:?}"
    );
  }
}

#[test]
fn the_copy_binding_copies_the_full_url() {
  use base64::Engine;
  let mut panel = AuthPanel::new("Login to Anthropic (Claude Pro/Max)");
  panel.show_auth_url(LONG_URL.to_string(), None);
  let mut sink = sink();
  panel.handle_key("c", &kb(), &mut sink);
  let crate::input::clipboard::OscSink::Buffer(bytes) = sink else {
    panic!("the buffer sink");
  };
  let encoded = base64::engine::general_purpose::STANDARD.encode(LONG_URL);
  assert_eq!(
    String::from_utf8(bytes).expect("utf8"),
    format!("\x1b]52;c;{encoded}\x07")
  );
}

#[test]
fn a_long_pasted_redirect_url_submits_whole() {
  let redirect = format!(
    "http://localhost:53692/callback?code={}&state={}",
    "c".repeat(120),
    "s".repeat(43)
  );
  let (mut panel, mut answer) = mount_paste();
  panel.handle_paste(&redirect);
  let rows = frame_text(&mut panel);
  assert!(rows
    .iter()
    .all(|row| crate::render::width::str_width(row) <= 90));
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(answer.try_recv(), Ok(Some(redirect)));
}

#[test]
fn a_rejection_notice_rides_the_next_paste_field_until_submit() {
  let mut panel = AuthPanel::new("Login to Anthropic (Claude Pro/Max)");
  panel.show_auth_url("https://fixture.example/authorize".to_string(), None);
  panel.push_progress("Exchanging authorization code for tokens...");
  panel.show_notice("That address is from a different login attempt.");
  let (reply, mut answer) = oneshot::channel();
  panel.mount_paste(
    "Paste redirect URL below:",
    PastePromptTone::Muted,
    PasteStyle::Visible,
    false,
    reply,
  );
  let rows = frame_text(&mut panel);
  assert!(
    !rows.iter().any(|row| row.contains("Exchanging")),
    "{rows:?}"
  );
  let field = rows
    .iter()
    .position(|row| row.contains("Paste value"))
    .expect("the field");
  assert_eq!(
    rows[field + 1],
    " That address is from a different login attempt."
  );
  panel.handle_paste("the-code#the-state");
  panel.handle_key("enter", &kb(), &mut sink());
  assert_eq!(
    answer.try_recv(),
    Ok(Some("the-code#the-state".to_string()))
  );
  let rows = frame_text(&mut panel);
  assert!(
    !rows.iter().any(|row| row.contains("different login")),
    "{rows:?}"
  );
}
