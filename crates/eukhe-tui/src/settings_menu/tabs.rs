use super::SettingsMenuRow;
use crate::theme::{Theme, ThemeColor};
use crate::width::truncate_line;
use crate::{Line, Span};

struct TabLayout {
  name: &'static str,
  ids: &'static [&'static str],
}

const TAB_LAYOUT: &[TabLayout] = &[
  TabLayout {
    name: "General",
    ids: &[
      "autocompact",
      "steering-mode",
      "follow-up-mode",
      "quiet-startup",
      "warnings",
    ],
  },
  TabLayout {
    name: "Models",
    ids: &[
      "thinking",
      "transport",
      "default-service-tier",
      "workflow-size",
    ],
  },
  TabLayout {
    name: "Display",
    ids: &[
      "theme",
      "show-images",
      "auto-resize-images",
      "block-images",
      "mermaid-rendering",
      "chat-detail",
    ],
  },
  TabLayout {
    name: "Terminal",
    ids: &["fullscreen", "terminal-progress", "clear-on-shrink"],
  },
  TabLayout {
    name: "Editor",
    ids: &[
      "editor-padding",
      "autocomplete-max-visible",
      "show-hardware-cursor",
    ],
  },
  TabLayout {
    name: "Agents",
    ids: &[
      "skill-commands",
      "builtin-skills",
      "idle-eviction-minutes",
      "tree-filter-mode",
    ],
  },
];

pub(crate) fn row_indices(rows: &[SettingsMenuRow]) -> Vec<(&'static str, Vec<usize>)> {
  if rows.is_empty() {
    return Vec::new();
  }
  let mut covered = vec![false; rows.len()];
  let tabs = TAB_LAYOUT
    .iter()
    .map(|tab| {
      (
        tab.name,
        tab
          .ids
          .iter()
          .map(|id| {
            let index = rows
              .iter()
              .position(|row| row.id == *id)
              .unwrap_or_else(|| {
                panic!("the settings tab layout names {id}, which no settings row provides")
              });
            covered[index] = true;
            index
          })
          .collect(),
      )
    })
    .collect();
  if let Some((_, row)) = rows.iter().enumerate().find(|(index, _)| !covered[*index]) {
    panic!("the settings row {} rides no tab", row.id);
  }
  tabs
}

pub(crate) fn strip_row(
  theme: &Theme,
  width: usize,
  names: &[&'static str],
  active: usize,
) -> Line {
  let mut line: Line = vec![Span::raw("  ")];
  for (index, name) in names.iter().enumerate() {
    if index > 0 {
      line.push(Span::raw("    "));
    }
    line.push(theme.fg_span(ThemeColor::Dim, (index + 1).to_string()));
    line.push(Span::raw(" "));
    line.push(if index == active {
      theme.bold(theme.fg_span(ThemeColor::Text, name.to_string()))
    } else {
      theme.fg_span(ThemeColor::Muted, name.to_string())
    });
  }
  truncate_line(&line, width, "")
}

#[cfg(test)]
#[path = "tabs_tabs_tests_tests.rs"]
mod tabs_tests;
