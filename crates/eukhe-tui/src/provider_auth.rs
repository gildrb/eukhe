use std::pin::Pin;

use crate::fuzzy::fuzzy_filter;
use crate::keybindings::KeybindingsManager;
use crate::menu_panel::{key_hint, menu_move_selection, menu_row, search_field_lines};
use crate::search_input::SearchInput;
use crate::theme::{Theme, ThemeColor};
use crate::Line;

/// The credential type a provider row logs in with (TS `authType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthType {
  Oauth,
  ApiKey,
}

impl AuthType {
  /// The row's auth label (TS `authLabel`).
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      AuthType::Oauth => "subscription",
      AuthType::ApiKey => "api key",
    }
  }
}

/// How the login runs: the TUI prompts for the key in the panel, or the
/// composition root runs the provider's flow against the inline auth
/// panel (TS splits the same way: `showApiKeyLoginDialog` vs the
/// OAuth/Bedrock login dialogs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFlow {
  /// Prompt for the key in the panel (TS `showPrompt("Enter API key:")`).
  ApiKeyPrompt,
  /// Run the flow through the inline auth panel (browser OAuth, the
  /// MCP device flow).
  TerminalFlow,
}

/// The status indicator of one row (TS `formatStatusIndicator`: the label
/// plus its theme color).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthStatusIndicator {
  pub style: AuthStatusStyle,
  pub label: String,
}

/// The status label's color (TS `theme.fg` kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatusStyle {
  Success,
  Warning,
  Muted,
}

/// One provider row (TS `AuthSelectorProvider` plus its rendered
/// status).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
  pub id: String,
  pub name: String,
  pub auth_type: AuthType,
  /// The row's status indicator; `None` hides the trailing meta (TS's
  /// unconfigured non-stale inline case).
  pub status: Option<AuthStatusIndicator>,
  /// The login flow the row runs.
  pub flow: AuthFlow,
  /// Whether a usable credential exists (TS
  /// `getProviderAuthStatus(id).configured`), distinct from the
  /// display indicator.
  pub configured: bool,
  /// Whether this build carries the row's login flow (the codex
  /// subscription row does; the not-yet-ported subscription providers
  /// do not). An unavailable row renders dimmed with the "not
  /// available" annotation and Enter is inert -- the menu states the
  /// dead-end BEFORE selection instead of error-walling after it.
  pub available: bool,
  /// A logout row's account: the text that names it to
  /// [`ProviderAuthCommands::logout`] (its identity, or its place when it
  /// has none). `None` on login rows and on an MCP server's row.
  pub account: Option<String>,
}

/// The outcome of one login/logout flow: the status row to show, the
/// error row, or a silent cancel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAuthOutcome {
  Status(String),
  Error(String),
  /// The flow was cancelled (TS `AuthenticationResult`'s `cancelled`
  /// state): silent -- no status row, no error row.
  Cancelled,
}

/// One stored account of a provider, as `/accounts` lists it (its place
/// is its position, from 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
  /// Who the login signs in as; empty when it names no one.
  pub identity: String,
  /// The list's name for it: the identity, else `account <place>`.
  pub label: String,
  /// The local time its usage limit resets (`14:05`, `Sat 14:05`), while
  /// the limit lasts.
  pub limited_until: Option<String>,
}

/// The stored accounts of one provider, in login order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAccounts {
  pub provider: String,
  pub accounts: Vec<AccountRow>,
}

/// The boxed-future shape of the hook's methods.
pub type ProviderRowsFuture = Pin<Box<dyn std::future::Future<Output = Vec<ProviderRow>> + Send>>;
pub type ProviderAuthFuture =
  Pin<Box<dyn std::future::Future<Output = ProviderAuthOutcome> + Send>>;
pub type ProviderAccountsFuture =
  Pin<Box<dyn std::future::Future<Output = Vec<ProviderAccounts>> + Send>>;

/// The `/accounts` listing: per provider, each account by place and
/// label, `(this session)` on the account `session` names for the
/// provider (provider id -> identity), and its limit while it lasts.
///
/// ```text
/// anthropic
///   1. a@x.com [org-1]   (this session)
///   2. b@y.com [org-2]   limited until 14:05
/// ```
#[must_use]
pub fn accounts_text(
  providers: &[ProviderAccounts],
  session: &std::collections::BTreeMap<String, String>,
) -> String {
  if providers.is_empty() {
    return "No stored accounts.".to_string();
  }
  providers
    .iter()
    .flat_map(|provider| {
      let width = provider
        .accounts
        .iter()
        .map(|account| crate::width::str_width(&account.label))
        .max()
        .unwrap_or(0);
      let pinned = session.get(&provider.provider);
      std::iter::once(provider.provider.clone()).chain(provider.accounts.iter().enumerate().map(
        move |(at, account)| {
          let marks: Vec<String> = [
            (pinned == Some(&account.identity)).then(|| "(this session)".to_string()),
            account
              .limited_until
              .as_ref()
              .map(|until| format!("limited until {until}")),
          ]
          .into_iter()
          .flatten()
          .collect();
          let pad = width - crate::width::str_width(&account.label);
          let line = format!(
            "  {}. {}{}   {}",
            at + 1,
            account.label,
            " ".repeat(pad),
            marks.join(", ")
          );
          line.trim_end().to_string()
        },
      ))
    })
    .collect::<Vec<_>>()
    .join("\n")
}

/// `/login` + `/logout` provider auth, implemented by the composition
/// root (credential storage, OAuth flows, and the provider catalog stay
/// above this crate).
pub trait ProviderAuthCommands: Send + Sync {
  /// TS `getLoginProviderOptions`: the provider rows sorted TS-style
  /// (configured first, oauth before api key, then by name).
  fn login_options(&self) -> ProviderRowsFuture;
  /// The `/logout` rows: one per stored account (`<provider>: <label>`)
  /// and per MCP server credential, sorted by name.
  fn logout_options(&self) -> ProviderRowsFuture;
  /// TS `loginProvider`: store the key for `ApiKeyPrompt` rows. The
  /// unavailable rows never reach this (the menu marks them before
  /// selection); an OAuth row arriving here answers the silent
  /// cancel, never an error wall.
  fn login(&self, provider: &ProviderRow, api_key: Option<&str>) -> ProviderAuthFuture;
  /// TS `loginProvider` for the panel-driven flows (the MCP OAuth
  /// login, the subscription logins): the TUI mounts the inline auth
  /// panel ([`crate::auth_panel`]) and services the flow's requests
  /// while it runs in the background; the future settles the flow's
  /// outcome (the session sends it back through the panel channel).
  fn login_on_panel(
    &self,
    provider: &ProviderRow,
    panel: crate::auth_panel::AuthPanelHandle,
  ) -> ProviderAuthFuture;
  /// Remove one stored account of `provider`: the one `account` names
  /// (a place from 1 or an identity); `None` removes the provider's only
  /// account (an MCP server's credential), and with several answers the
  /// error that lists them.
  fn logout(&self, provider: &str, account: Option<&str>) -> ProviderAuthFuture;
  /// Each provider's stored accounts (MCP servers left out), sorted by
  /// provider id.
  fn accounts(&self) -> ProviderAccountsFuture;
  /// TS `getAnthropicSubscriptionAuthWarning`: the composition root
  /// reports the subscription-auth warning text when the stored
  /// Anthropic credential is an OAuth login or the resolved key is a
  /// subscription token (`sk-ant-oat...`); `None` when it is not.
  fn anthropic_subscription_warning(&self) -> ProviderWarningFuture;
}

/// The boxed-future shape of the subscription-auth warning lookup.
pub type ProviderWarningFuture =
  Pin<Box<dyn std::future::Future<Output = Option<&'static str>> + Send>>;

/// The handle the interactive options carry.
#[derive(Clone)]
pub struct ProviderAuthCommandsHandle(pub std::sync::Arc<dyn ProviderAuthCommands>);

impl std::fmt::Debug for ProviderAuthCommandsHandle {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ProviderAuthCommandsHandle").finish()
  }
}

/// The Codex Subscription provider's id (the wire identifier eukhe-core's
/// auth exports; carried here too because the TUI does not link the
/// session engine).
pub const OPENAI_CODEX_PROVIDER_ID: &str = "openai-codex";

/// The other subscription providers' ids (the same wire identifiers,
/// carried the same way).
pub const ANTHROPIC_PROVIDER_ID: &str = "anthropic";
pub const GITHUB_COPILOT_PROVIDER_ID: &str = "github-copilot";
pub const XAI_PROVIDER_ID: &str = "xai";

/// The subscription rows whose logins run on the panel (TS
/// `loginProvider`'s oauth dispatch): every flow checks the
/// cooperative cancel flag (#2770).
pub const SUBSCRIPTION_PROVIDER_IDS: [&str; 4] = [
  ANTHROPIC_PROVIDER_ID,
  GITHUB_COPILOT_PROVIDER_ID,
  OPENAI_CODEX_PROVIDER_ID,
  XAI_PROVIDER_ID,
];
/// The TS list geometry (`PREFERRED_VISIBLE_PROVIDERS`).
const PREFERRED_VISIBLE_PROVIDERS: usize = 8;

/// The panel's search placeholder (TS `MenuSearchInput("Search
/// providers")`).
const SEARCH_PLACEHOLDER: &str = "Search providers";

/// The unavailable row's trailing annotation (the menu rule: a row
/// without a login flow in this build states it BEFORE selection).
const NOT_AVAILABLE_LABEL: &str = "not available";

/// One key press while the selector owns the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSelectorAction {
  /// Navigation or filter editing only.
  None,
  /// Esc, ctrl+c: close the selector.
  Cancel,
  /// Enter on a login row: run the provider's flow. `Some(key)` is the
  /// panel-prompted key; the panel-driven flows carry `None`.
  Login {
    provider: ProviderRow,
    api_key: Option<String>,
  },
  /// The prompted key was empty: the TS error row.
  LoginError { message: String },
  /// Enter on a logout row: remove the credential.
  Logout { provider: ProviderRow },
}

enum Mode {
  List,
  /// The API-key prompt (TS `LoginDialogComponent.showPrompt`).
  Prompt {
    provider: ProviderRow,
    input: SearchInput,
  },
}

/// Which command the selector serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthSelectorKind {
  /// `/login`: the provider catalog.
  Login,
  /// `/logout`: the stored credentials.
  Logout,
}

/// The providers selector (`/login` and `/logout` panels).
pub struct ProviderAuthSelector {
  kind: AuthSelectorKind,
  mode: Mode,
  providers: Vec<ProviderRow>,
  filtered: Vec<usize>,
  selected: usize,
  search: SearchInput,
  visible: usize,
}

impl ProviderAuthSelector {
  /// Build the selector over the hook's rows. Login rows default to the
  /// Provider tab; the empty list still opens (TS renders the empty
  /// message in the panel).
  #[must_use]
  pub fn new(kind: AuthSelectorKind, providers: Vec<ProviderRow>) -> Self {
    let mut selector = ProviderAuthSelector {
      kind,
      mode: Mode::List,
      providers,
      filtered: Vec::new(),
      selected: 0,
      search: SearchInput::new(),
      visible: PREFERRED_VISIBLE_PROVIDERS,
    };
    selector.refilter();
    selector
  }

  /// Preselect a provider's row (the model-picker sign-in route mounts
  /// the selector on the row the picked model needs; TS
  /// `ensureModelProviderConfigured` runs the same provider's flow).
  /// A provider without a row keeps the top selection.
  pub fn preselect_provider(&mut self, provider_id: &str) {
    if let Some(position) = self
      .filtered
      .iter()
      .position(|index| self.providers[*index].id == provider_id)
    {
      self.selected = position;
    }
  }

  /// The panel title (TS `OAuthSelectorOptions.title`; the API-key
  /// prompt is TS `showApiKeyLoginDialog`'s `Login to {provider}`).
  fn title(&self) -> String {
    match &self.mode {
      Mode::Prompt { provider, .. } => format!("Login to {}", provider.name),
      Mode::List if self.is_logout() => "Saved Credentials".to_string(),
      Mode::List => "Providers".to_string(),
    }
  }

  /// The panel subtitle (TS `MenuPanel` subtitle).
  fn subtitle(&self) -> String {
    if self.is_logout() && matches!(self.mode, Mode::List) {
      return "Choose a credential to remove.".to_string();
    }
    String::new()
  }

  fn refilter(&mut self) {
    let query = self.search.value().to_string();
    let rows: Vec<usize> = self
      .providers
      .iter()
      .enumerate()
      .map(|(index, _)| index)
      .collect();
    self.filtered = if query.is_empty() {
      rows
    } else {
      fuzzy_filter(&rows, &query, |index| {
        let provider = &self.providers[*index];
        format!(
          "{} {} {}",
          provider.name,
          provider.id,
          provider.auth_type.label()
        )
      })
    };
    self.selected = 0;
  }

  fn selected_row(&self) -> Option<ProviderRow> {
    self
      .filtered
      .get(self.selected)
      .map(|index| self.providers[*index].clone())
  }

  /// One bracketed paste (TS routes the raw data to the open input):
  /// the API-key prompt takes it, the provider search filters with it.
  pub fn paste(&mut self, text: &str) {
    match &mut self.mode {
      Mode::Prompt { input, .. } => input.paste(text),
      Mode::List => {
        let previous = self.search.value().to_string();
        self.search.paste(text);
        if self.search.value() != previous {
          self.refilter();
        }
      }
    }
  }

  /// One key id (TS `handleInput`).
  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> AuthSelectorAction {
    if key == "ctrl+c" {
      return AuthSelectorAction::Cancel;
    }
    let matches = kb.matcher(key);
    match &mut self.mode {
      Mode::Prompt { provider, input } => {
        if matches("tui.select.cancel") {
          self.mode = Mode::List;
          return AuthSelectorAction::None;
        }
        if matches("tui.select.confirm") {
          let key_text = input.value().trim().to_string();
          let provider = provider.clone();
          if key_text.is_empty() {
            return AuthSelectorAction::LoginError {
              message: format!(
                "Failed to save API key for {}: API key cannot be empty.",
                provider.name
              ),
            };
          }
          self.mode = Mode::List;
          return AuthSelectorAction::Login {
            provider,
            api_key: Some(key_text),
          };
        }
        input.handle_key(key, kb);
        AuthSelectorAction::None
      }
      Mode::List => {
        if matches("tui.select.cancel") {
          return AuthSelectorAction::Cancel;
        }
        if let Some(selected) = menu_move_selection(
          self.filtered.len(),
          self.selected,
          self.visible,
          true,
          matches,
        ) {
          self.selected = selected;
          return AuthSelectorAction::None;
        }
        if matches("tui.select.confirm") {
          return self.confirm();
        }
        // Everything else edits the search field.
        let previous = self.search.value().to_string();
        self.search.handle_key(key, kb);
        if self.search.value() != previous {
          self.refilter();
        }
        AuthSelectorAction::None
      }
    }
  }

  /// Enter on the selected row: a logout row removes its account, an
  /// API-key row opens the key prompt, an available panel row hands its
  /// flow over.
  fn confirm(&mut self) -> AuthSelectorAction {
    let Some(provider) = self.selected_row() else {
      return AuthSelectorAction::None;
    };
    if self.is_logout() {
      return AuthSelectorAction::Logout { provider };
    }
    match provider.flow {
      AuthFlow::ApiKeyPrompt => {
        self.mode = Mode::Prompt {
          provider,
          input: SearchInput::new(),
        };
        AuthSelectorAction::None
      }
      AuthFlow::TerminalFlow if !provider.available => AuthSelectorAction::None,
      AuthFlow::TerminalFlow => AuthSelectorAction::Login {
        provider,
        api_key: None,
      },
    }
  }

  /// `/login <provider>`: select the provider's row (its subscription
  /// row before its API-key row) and start its login as Enter would (the
  /// API-key prompt opens on the selector, a panel flow is handed over).
  /// `None` when the selector has no such row.
  pub fn start_login(&mut self, provider_id: &str) -> Option<AuthSelectorAction> {
    let row_of = |auth_type: Option<AuthType>| {
      self.filtered.iter().position(|index| {
        let row = &self.providers[*index];
        row.id == provider_id && auth_type.is_none_or(|kind| kind == row.auth_type)
      })
    };
    let position = row_of(Some(AuthType::Oauth)).or_else(|| row_of(None))?;
    self.selected = position;
    Some(self.confirm())
  }

  /// Whether the selector serves `/logout`.
  fn is_logout(&self) -> bool {
    self.kind == AuthSelectorKind::Logout
  }

  /// The panel's rendered rows. The hint rows render the effective
  /// bindings, so a user `keybindings.json` override moves the hint
  /// with the handler.
  pub fn render(&mut self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let framed = self.is_logout() || !matches!(self.mode, Mode::List);
    if framed {
      lines.push(vec![theme.fg_span(
        ThemeColor::BorderMuted,
        crate::glyphs::RULE.repeat(width.max(1)),
      )]);
      lines.push(vec![
        theme.fg_span(ThemeColor::Muted, format!(" {}", self.title()))
      ]);
      if !self.subtitle().is_empty() {
        lines.push(vec![
          theme.fg_span(ThemeColor::Muted, format!(" {}", self.subtitle()))
        ]);
      }
    }
    match &self.mode {
      Mode::Prompt { input, .. } => {
        lines.push(Vec::new());
        lines.push(vec![
          crate::Span::raw(" ".to_string()),
          theme.fg_span(ThemeColor::Text, "Enter API key:".to_string()),
        ]);
        lines.push(crate::menu_panel::login_field_row(
          theme,
          width,
          input.value(),
          input.cursor(),
          true,
          crate::auth_panel::PASTE_PLACEHOLDER,
        ));
        lines.push(Vec::new());
        lines.push(crate::auth_panel::auth_actions_row(
          theme, width, kb, true, None,
        ));
        return lines;
      }
      Mode::List => {}
    }
    let mut search = search_field_lines(
      theme,
      width,
      self.search.value(),
      self.search.cursor(),
      false,
      SEARCH_PLACEHOLDER,
    );
    lines.append(&mut search);
    // The list window, centered on the selection (TS `updateList`).
    let count = self.filtered.len();
    let visible = self.visible.min(count.max(1));
    let start = if count > visible {
      self
        .selected
        .saturating_sub(visible / 2)
        .min(count - visible)
    } else {
      0
    };
    let end = (start + visible).min(count);
    for index in start..end {
      let Some(provider) = self.filtered.get(index).map(|i| &self.providers[*i]) else {
        continue;
      };
      let selected = index == self.selected;
      let label = format!("{} - {}", provider.name, provider.auth_type.label());
      let primary = if provider.available {
        vec![crate::Span::raw(label)]
      } else {
        vec![theme.fg_span(ThemeColor::Muted, label)]
      };
      let mut trailing: Vec<String> = provider
        .status
        .as_ref()
        .map_or_default(|status| vec![status.label.clone()]);
      if !provider.available {
        trailing.push(NOT_AVAILABLE_LABEL.to_string());
      }
      let trailing_refs: Vec<crate::menu_panel::MenuSegment> = trailing
        .iter()
        .map(|segment| crate::menu_panel::MenuSegment::muted(segment))
        .collect();
      let row = menu_row(theme, width, primary, &trailing_refs, selected);
      lines.push(row);
    }
    if start > 0 || end < count {
      lines.push(vec![theme.fg_span(
        ThemeColor::Muted,
        format!("  ({}/{})", self.selected + 1, count),
      )]);
    }
    if count == 0 {
      let message = if self.providers.is_empty() {
        if self.is_logout() {
          "No providers logged in. Use /login first."
        } else {
          "No providers available"
        }
      } else {
        "No matching providers"
      };
      lines.push(vec![theme.fg_span(ThemeColor::Muted, message.to_string())]);
    }
    // The selected row's status detail (TS's inline detail row).
    if count > 0 {
      if let Some(provider) = self.selected_row() {
        if let Some(status) = provider.status {
          lines.push(Vec::new());
          lines.push(vec![
            theme.fg_span(ThemeColor::Muted, format!(" {}", status.label))
          ]);
        }
      }
    }
    let hints = [
      key_hint(kb, &["tui.select.up", "tui.select.down"], "navigate"),
      key_hint(kb, &["tui.select.confirm"], "select"),
      key_hint(kb, &["tui.select.cancel"], "cancel"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<String>>()
    .join("  ");
    lines.push(vec![theme.fg_span(ThemeColor::Muted, format!("  {hints}"))]);
    if framed {
      lines.push(vec![theme.fg_span(
        ThemeColor::Border,
        crate::glyphs::RULE.repeat(width.max(1)),
      )]);
    } else {
      lines.push(Vec::new());
    }
    lines
  }
}

#[cfg(test)]
#[path = "provider_auth_tests.rs"]
mod tests;
