use std::pin::Pin;

use crate::input::fuzzy::fuzzy_filter;
use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{key_hint, menu_move_selection, menu_row, search_field_lines};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::Line;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthType {
  Oauth,
  ApiKey,
}

impl AuthType {
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      AuthType::Oauth => "subscription",
      AuthType::ApiKey => "api key",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFlow {
  ApiKeyPrompt,
  TerminalFlow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthStatusIndicator {
  pub style: AuthStatusStyle,
  pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatusStyle {
  Success,
  Warning,
  Muted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
  pub id: String,
  pub name: String,
  pub auth_type: AuthType,
  pub status: Option<AuthStatusIndicator>,
  pub flow: AuthFlow,
  pub configured: bool,
  pub available: bool,
  pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAuthOutcome {
  Status(String),
  Error(String),
  Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
  pub identity: String,
  pub label: String,
  pub limited_until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAccounts {
  pub provider: String,
  pub accounts: Vec<AccountRow>,
}

pub type ProviderRowsFuture = Pin<Box<dyn std::future::Future<Output = Vec<ProviderRow>> + Send>>;
pub type ProviderAuthFuture =
  Pin<Box<dyn std::future::Future<Output = ProviderAuthOutcome> + Send>>;
pub type ProviderAccountsFuture =
  Pin<Box<dyn std::future::Future<Output = Vec<ProviderAccounts>> + Send>>;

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
        .map(|account| crate::render::width::str_width(&account.label))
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
          let pad = width - crate::render::width::str_width(&account.label);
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

pub trait ProviderAuthCommands: Send + Sync {
  fn login_options(&self) -> ProviderRowsFuture;
  fn logout_options(&self) -> ProviderRowsFuture;
  fn login(&self, provider: &ProviderRow, api_key: Option<&str>) -> ProviderAuthFuture;
  fn login_on_panel(
    &self,
    provider: &ProviderRow,
    panel: crate::panels::auth_panel::AuthPanelHandle,
  ) -> ProviderAuthFuture;
  fn logout(&self, provider: &str, account: Option<&str>) -> ProviderAuthFuture;
  fn accounts(&self) -> ProviderAccountsFuture;
  fn anthropic_subscription_warning(&self) -> ProviderWarningFuture;
}

pub type ProviderWarningFuture =
  Pin<Box<dyn std::future::Future<Output = Option<&'static str>> + Send>>;

#[derive(Clone)]
pub struct ProviderAuthCommandsHandle(pub std::sync::Arc<dyn ProviderAuthCommands>);

impl std::fmt::Debug for ProviderAuthCommandsHandle {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ProviderAuthCommandsHandle").finish()
  }
}

pub const OPENAI_CODEX_PROVIDER_ID: &str = "openai-codex";

pub const ANTHROPIC_PROVIDER_ID: &str = "anthropic";
pub const GITHUB_COPILOT_PROVIDER_ID: &str = "github-copilot";
pub const XAI_PROVIDER_ID: &str = "xai";

pub const SUBSCRIPTION_PROVIDER_IDS: [&str; 4] = [
  ANTHROPIC_PROVIDER_ID,
  GITHUB_COPILOT_PROVIDER_ID,
  OPENAI_CODEX_PROVIDER_ID,
  XAI_PROVIDER_ID,
];
const PREFERRED_VISIBLE_PROVIDERS: usize = 8;

const SEARCH_PLACEHOLDER: &str = "Search providers";

const NOT_AVAILABLE_LABEL: &str = "not available";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSelectorAction {
  None,
  Cancel,
  Login {
    provider: ProviderRow,
    api_key: Option<String>,
  },
  LoginError {
    message: String,
  },
  Logout {
    provider: ProviderRow,
  },
}

enum Mode {
  List,
  Prompt {
    provider: ProviderRow,
    input: SearchInput,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthSelectorKind {
  Login,
  Logout,
}

pub struct ProviderAuthSelector {
  kind: AuthSelectorKind,
  mode: Mode,
  providers: Vec<ProviderRow>,
  filtered: Vec<usize>,
  selected: usize,
  search: SearchInput,
  visible: usize,
  loading: bool,
}

impl ProviderAuthSelector {
  pub(crate) fn loading(kind: AuthSelectorKind) -> Self {
    let mut selector = Self::new(kind, Vec::new());
    selector.loading = true;
    selector
  }

  pub(crate) fn finish_loading(&mut self, rows: Vec<ProviderRow>) {
    self.providers = rows;
    self.loading = false;
    self.refilter();
  }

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
      loading: false,
    };
    selector.refilter();
    selector
  }

  pub fn preselect_provider(&mut self, provider_id: &str) {
    if let Some(position) = self
      .filtered
      .iter()
      .position(|index| self.providers[*index].id == provider_id)
    {
      self.selected = position;
    }
  }

  fn title(&self) -> String {
    match &self.mode {
      Mode::Prompt { provider, .. } => format!("Login to {}", provider.name),
      Mode::List if self.is_logout() => "Saved Credentials".to_string(),
      Mode::List => "Providers".to_string(),
    }
  }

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
        let previous = self.search.value().to_string();
        self.search.handle_key(key, kb);
        if self.search.value() != previous {
          self.refilter();
        }
        AuthSelectorAction::None
      }
    }
  }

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

  fn is_logout(&self) -> bool {
    self.kind == AuthSelectorKind::Logout
  }

  pub fn render(&mut self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let framed = !self.loading && (self.is_logout() || !matches!(self.mode, Mode::List));
    if framed {
      lines.push(vec![theme.fg_span(
        ThemeColor::BorderMuted,
        crate::render::glyphs::RULE.repeat(width.max(1)),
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
        lines.push(crate::panels::menu_panel::login_field_row(
          theme,
          width,
          input.value(),
          input.cursor(),
          true,
          crate::panels::auth_panel::PASTE_PLACEHOLDER,
        ));
        lines.push(Vec::new());
        lines.push(crate::panels::auth_panel::auth_actions_row(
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
      let trailing_refs: Vec<crate::panels::menu_panel::MenuSegment> = trailing
        .iter()
        .map(|segment| crate::panels::menu_panel::MenuSegment::muted(segment))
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
      let message = if self.loading {
        "Loading providers…"
      } else if self.providers.is_empty() {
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
      (count > 0)
        .then(|| key_hint(kb, &["tui.select.up", "tui.select.down"], "navigate"))
        .flatten(),
      (count > 0)
        .then(|| key_hint(kb, &["tui.select.confirm"], "select"))
        .flatten(),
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
        crate::render::glyphs::RULE.repeat(width.max(1)),
      )]);
    } else {
      lines.push(Vec::new());
    }
    lines
  }
}

#[cfg(test)]
mod tests;
