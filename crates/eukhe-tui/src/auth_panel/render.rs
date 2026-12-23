use super::{
  hint_row, key_hint, login_field_row, scrub_controls, search_field_plain_row, AuthPanel,
  CopyStatus, KeybindingsManager, Line, Modifier, PanelInput, PastePromptTone, PasteStyle, Span,
  Theme, ThemeColor, BROWSER_DEFAULT_INSTRUCTIONS, PASTE_PLACEHOLDER, TOKEN_PLACEHOLDER,
};

impl AuthPanel {
  /// The panel's rendered rows (TS `MenuPanel`'s chrome over the
  /// `LoginDialogComponent` content: the borderMuted rule and the muted
  /// one-space title open it; the content is the blank `startContent`
  /// row, the progress block, the URL block, the paste field, and the
  /// auth-actions row last -- no bottom rule). A panel taller than
  /// `height` drops its least needed rows first -- spacer blanks, then
  /// the chrome, then the instructions from their end -- so the sign-in
  /// URL, the field, and the actions stay whole on a short or narrow
  /// screen.
  pub fn render(
    &mut self,
    theme: &Theme,
    width: usize,
    height: usize,
    kb: &KeybindingsManager,
  ) -> Vec<Line> {
    let width = width.max(1);
    // TS `MenuPanel` inline's chrome: the borderMuted rule and the
    // muted one-space title.
    let mut lines: Vec<Line> = vec![
      vec![theme.fg_span(ThemeColor::BorderMuted, crate::glyphs::RULE.repeat(width))],
      content_row(theme, width, ThemeColor::Muted, &self.title),
    ];
    if !self.content_open() {
      // TS renders the empty dialog as zero rows: only the chrome
      // shows.
      return lines;
    }
    let chrome_end = lines.len();
    let mut instruction_rows = 0..0;
    // TS `startContent`'s Spacer(1): the content's leading blank row.
    lines.push(Vec::new());
    // TS `showProgress`'s empty-content arm: the section title rides
    // the first progress line (text colour, TS `addSectionTitle`).
    if self.progress_open {
      lines.push(content_row(
        theme,
        width,
        ThemeColor::Text,
        "Preparing authentication",
      ));
    }
    for message in &self.progress {
      lines.push(content_row(theme, width, ThemeColor::Muted, message));
    }
    if let Some(url) = &self.auth_url {
      let safe = scrub_controls(url).replace('\n', "");
      lines.extend(crate::soft_wrap::rows(
        " ",
        &safe,
        theme.fg_style(ThemeColor::Text),
        width,
      ));
      // TS `addSectionSpacer`: the browser-step text reads apart
      // from the URL.
      lines.push(Vec::new());
      let instructions = self
        .auth_instructions
        .as_deref()
        .map_or_else(|| BROWSER_DEFAULT_INSTRUCTIONS.to_string(), scrub_controls);
      if let Some(code) = verification_code(&instructions) {
        // TS `addInstructions`' code arm: a blank row separates
        // the sign-in link from the code below it.
        lines.push(Vec::new());
        lines.push(content_row(
          theme,
          width,
          ThemeColor::Muted,
          "Verification code",
        ));
        let bold_code = vec![
          Span::raw(" ".to_string()),
          Span::styled(
            code,
            theme
              .fg_style(ThemeColor::Text)
              .add_modifier(Modifier::BOLD),
          ),
        ];
        lines.push(crate::width::truncate_line(&bold_code, width, ""));
      } else {
        let tone = if self.auth_instructions.is_some() {
          ThemeColor::Text
        } else {
          ThemeColor::Muted
        };
        let start = lines.len();
        lines.extend(wrapped_content_rows(theme, width, tone, &instructions));
        instruction_rows = start..lines.len();
      }
    }
    match &mut self.input {
      PanelInput::Working => {}
      PanelInput::Paste {
        prompt,
        tone,
        style,
        field,
        ..
      } => {
        if !self.progress.is_empty() || self.auth_url.is_some() {
          lines.push(Vec::new());
        }
        let prompt_tone = match tone {
          PastePromptTone::Muted => ThemeColor::Muted,
          PastePromptTone::Text => ThemeColor::Text,
        };
        lines.extend(wrapped_content_rows(theme, width, prompt_tone, prompt));
        match style {
          PasteStyle::Visible => lines.push(login_field_row(
            theme,
            width,
            field.value(),
            field.cursor(),
            true,
            PASTE_PLACEHOLDER,
          )),
          PasteStyle::Masked => lines.push(search_field_plain_row(
            theme,
            width,
            &crate::glyphs::MASK.repeat(field.value().chars().count()),
            field.value().chars().count(),
            true,
            TOKEN_PLACEHOLDER,
          )),
        }
        if let Some(notice) = &self.notice {
          lines.extend(wrapped_content_rows(
            theme,
            width,
            ThemeColor::Warning,
            notice,
          ));
        }
        if self.auth_url.is_some() {
          lines.push(Vec::new());
        } else {
          let hints = [
            key_hint(kb, &["tui.select.confirm"], "submit"),
            key_hint(kb, &["tui.select.cancel"], "cancel"),
          ]
          .into_iter()
          .flatten()
          .collect::<Vec<String>>()
          .join("  ");
          lines.push(hint_row(theme, width, &hints));
        }
      }
    }
    if let Some(waiting) = &self.waiting {
      if self.progress_open
        || !self.progress.is_empty()
        || self.auth_url.is_some()
        || !matches!(self.input, PanelInput::Working)
      {
        lines.push(Vec::new());
      }
      lines.push(content_row(theme, width, ThemeColor::Accent, waiting));
    }
    if self.auth_url.is_some() {
      lines.push(auth_actions_row(
        theme,
        width,
        kb,
        matches!(self.input, PanelInput::Paste { .. }),
        self.copy_status,
      ));
    }
    if lines.len() > height {
      let mut excess = lines.len() - height;
      let mut keep = vec![true; lines.len()];
      let blanks: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].is_empty()).collect();
      for index in blanks
        .into_iter()
        .chain(0..chrome_end)
        .chain(instruction_rows.rev())
      {
        if excess == 0 {
          break;
        }
        if keep[index] {
          keep[index] = false;
          excess -= 1;
        }
      }
      lines = lines
        .into_iter()
        .zip(keep)
        .filter_map(|(line, kept)| kept.then_some(line))
        .collect();
    }
    lines
  }
}

/// TS `isTextEntryKeybinding` over one bound key id: a binding whose
/// final part is a single character (or `space`) with no ctrl/alt
/// modifier is the field's text while the paste field shows.
fn is_text_entry_keybinding(key: &str) -> bool {
  let parts: Vec<&str> = key.split('+').collect();
  let key_part = parts.last().copied().unwrap_or("");
  !parts.iter().any(|part| *part == "ctrl" || *part == "alt")
    && (key_part == "space" || key_part.chars().count() == 1)
}

/// TS `getAuthActionsText`: the key-hint row that rides the panel's last
/// row -- the submit hint while the field is visible, the copy status, the
/// copy hint, and the cancel hint, joined by two spaces (the provider
/// selector's API-key prompt renders the same row).
pub(crate) fn auth_actions_row(
  theme: &Theme,
  width: usize,
  keybindings: &KeybindingsManager,
  input_visible: bool,
  copy_state: Option<CopyStatus>,
) -> Line {
  let mut row: Line = vec![Span::raw(" ".to_string())];
  let mut parts: Vec<Line> = Vec::new();
  if input_visible {
    if let Some(hint) = key_hint_row(theme, keybindings, "tui.select.confirm", "submit") {
      parts.push(hint);
    }
  }
  if let Some(state) = copy_state {
    let (tone, text) = match state {
      CopyStatus::Copied => (ThemeColor::Success, "Copied sign-in link"),
      CopyStatus::Requested => (
        ThemeColor::Warning,
        "Sign-in link sent to terminal clipboard (unconfirmed)",
      ),
      CopyStatus::Failed => (ThemeColor::Error, "Failed to copy sign-in link"),
    };
    parts.push(vec![theme.fg_span(tone, text.to_string())]);
  }
  let mut copy_keys = keybindings.get_keys("app.clipboard.copyLoginUrl");
  if input_visible {
    copy_keys.retain(|key| !is_text_entry_keybinding(key));
  } else {
    copy_keys.truncate(1);
  }
  if !copy_keys.is_empty() {
    let action = if copy_state == Some(CopyStatus::Failed) {
      "retry"
    } else {
      "copy"
    };
    parts.push(vec![
      Span::styled(
        crate::keybindings::format_key_text(&copy_keys.join("/")),
        theme.fg_style(ThemeColor::Dim),
      ),
      Span::styled(format!(" {action}"), theme.fg_style(ThemeColor::Muted)),
    ]);
  }
  if let Some(hint) = key_hint_row(theme, keybindings, "tui.select.cancel", "cancel") {
    parts.push(hint);
  }
  for (index, part) in parts.into_iter().enumerate() {
    if index > 0 {
      row.push(Span::raw("  ".to_string()));
    }
    row.extend(part);
  }
  crate::width::truncate_line(&row, width, "")
}

/// One content row at the panel's single-column indent: `" {text}"` in
/// `tone`, truncated to the frame width (TS `MenuPanel` inline prefixes
/// each child row with one space).
fn content_row(theme: &Theme, width: usize, tone: ThemeColor, text: &str) -> Line {
  crate::width::truncate_line(
    &vec![
      Span::raw(" ".to_string()),
      theme.fg_span(tone, text.to_string()),
    ],
    width,
    "",
  )
}

/// Content rows at the panel's indent, word-wrapped to the frame width
/// so no step of the instructions is cut off.
fn wrapped_content_rows(theme: &Theme, width: usize, tone: ThemeColor, text: &str) -> Vec<Line> {
  crate::width::wrap_text(text, width.saturating_sub(1).max(1))
    .into_iter()
    .map(|row| {
      let text: String = row.iter().map(|span| span.content.as_str()).collect();
      vec![Span::raw(" ".to_string()), theme.fg_span(tone, text)]
    })
    .collect()
}

/// TS `keyHint`: the dim key label over the muted ` {action}` -- one
/// hint part of the auth-actions row. An unbound action is omitted: the
/// hint never advertises a key the surface does not handle.
fn key_hint_row(
  theme: &Theme,
  keybindings: &KeybindingsManager,
  binding: &str,
  action: &str,
) -> Option<Line> {
  let label = keybindings.key_text(binding);
  if label.is_empty() {
    return None;
  }
  Some(vec![
    Span::styled(label, theme.fg_style(ThemeColor::Dim)),
    Span::styled(format!(" {action}"), theme.fg_style(ThemeColor::Muted)),
  ])
}

/// TS `addInstructions`' code arm (`/^(?:Code|Enter code):\s*(.+)$/i`):
/// the verification code the browser instructions carry, rendered below
/// the muted label. The TS `.` stops at line terminators and `$` anchors
/// the string's end, so a multi-line `Code: ABC\nmore instructions`
/// matches no code arm at all -- the instructions render as provider
/// text.
pub(super) fn verification_code(instructions: &str) -> Option<String> {
  let trimmed = instructions.trim();
  for prefix in ["Enter code:", "Code:"] {
    let head: String = trimmed.chars().take(prefix.chars().count()).collect();
    if head.eq_ignore_ascii_case(prefix) {
      let code: String = trimmed
        .chars()
        .skip(prefix.chars().count())
        .collect::<String>()
        .trim()
        .to_string();
      if !code.is_empty() && !code.contains('\n') && !code.contains('\r') {
        return Some(code);
      }
    }
  }
  None
}
