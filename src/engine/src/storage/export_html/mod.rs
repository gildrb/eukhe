use std::path::Path;

use anyhow::{bail, Context as _, Result};
use base64::Engine as _;
use eukhe_chord::context::Context;
use serde::Serialize;
use serde_json::Value;

use crate::storage::history::manager::SessionManager;
use crate::storage::{read_export_data, SessionLocation};
use eukhe_types::session::FileEntry;

use self::theme::export_theme;

#[cfg(test)]
mod fixtures;
mod theme;

pub const EXPORT_APP_NAME: &str = "eukhe";

const TEMPLATE_HTML: &str = include_str!("../../../assets/export-html/template.html");
const TEMPLATE_CSS: &str = include_str!("../../../assets/export-html/template.css");
const TEMPLATE_JS: &str = include_str!("../../../assets/export-html/template.js");
const MARKED_JS: &str = include_str!("../../../assets/export-html/vendor/marked.min.js");
const HIGHLIGHT_JS: &str = include_str!("../../../assets/export-html/vendor/highlight.min.js");

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionExportData {
  pub header: Value,
  pub entries: Vec<Value>,
  pub leaf_id: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub system_prompt: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tools: Option<Vec<Value>>,
}

fn session_basename(session_file: &Path) -> String {
  let name = session_file
    .file_name()
    .map_or_default(|name| name.to_string_lossy().into_owned());
  if let Some(stripped) = name.strip_suffix(".jsonl") {
    stripped.to_string()
  } else {
    name
  }
}

#[must_use]
pub fn default_html_output_path(session_file: &Path) -> String {
  format!(
    "{EXPORT_APP_NAME}-session-{}.html",
    session_basename(session_file)
  )
}

fn generate_html(data: &SessionExportData, theme: &theme::ExportTheme) -> String {
  let session_data = serde_json::to_string(data).unwrap_or_default();
  let session_data = base64::engine::general_purpose::STANDARD.encode(session_data);
  let css = TEMPLATE_CSS
    .replacen("{{THEME_VARS}}", &theme.theme_vars, 1)
    .replacen("{{BODY_BG}}", &theme.body_bg.to_string(), 1)
    .replacen("{{CONTAINER_BG}}", &theme.container_bg.to_string(), 1)
    .replacen("{{INFO_BG}}", &theme.info_bg.to_string(), 1);
  TEMPLATE_HTML
    .replacen("{{CSS}}", &css, 1)
    .replacen("{{JS}}", TEMPLATE_JS, 1)
    .replacen("{{SESSION_DATA}}", &session_data, 1)
    .replacen("{{MARKED_JS}}", MARKED_JS, 1)
    .replacen("{{HIGHLIGHT_JS}}", HIGHLIGHT_JS, 1)
}

fn write_export(html: &str, session_file: &Path, output_path: Option<&str>) -> Result<String> {
  let output = output_path.map_or_else(|| default_html_output_path(session_file), str::to_string);
  std::fs::write(&output, html)?;
  Ok(output)
}

/// # Errors
pub fn export_session_to_html(
  data: &SessionExportData,
  theme: &eukhe_theme::Palette,
  session_file: &Path,
  output_path: Option<&str>,
) -> Result<String> {
  let html = generate_html(data, &export_theme(theme));
  write_export(&html, session_file, output_path)
}

/// # Errors
pub async fn export_from_path(
  input_path: &Path,
  output_path: Option<&str>,
  theme: &eukhe_theme::Palette,
  cx: &Context,
) -> Result<String> {
  let location = SessionLocation::from_path(input_path.to_path_buf());
  let location = match location
    .saved()
    .with_context(|| format!("checking {}", input_path.display()))?
  {
    Some(saved) => saved,
    None if input_path.try_exists()? => location,
    None => bail!("File not found: {}", input_path.display()),
  };
  let data = if let Some(data) = read_export_data(&location, cx).await? {
    data
  } else {
    let file = location.into_path();
    tokio::task::spawn_blocking(move || session_data_from_file(&file))
      .await
      .context("loading the legacy session file")??
  };
  if data.entries.is_empty() {
    bail!("Session has no entries to export: {}", input_path.display());
  }
  let html = generate_html(&data, &export_theme(theme));
  write_export(&html, input_path, output_path)
}

fn session_data_from_file(input_path: &Path) -> Result<SessionExportData> {
  let cwd = std::env::current_dir().unwrap_or_default();
  let mut manager = SessionManager::in_memory(&cwd);
  manager.set_session_file(input_path.to_path_buf(), None);
  let entries = manager.get_all_entries();
  let Some(header) = entries
    .iter()
    .find_map(|entry| {
      if let FileEntry::Header { .. } = entry {
        Some(serde_json::to_value(entry))
      } else {
        None
      }
    })
    .transpose()?
  else {
    bail!("Not a session file: {}", input_path.display());
  };
  let body: Vec<Value> = entries
    .iter()
    .filter(|entry| !matches!(entry, FileEntry::Header { .. }))
    .map(serde_json::to_value)
    .collect::<Result<_, serde_json::Error>>()?;
  let leaf_id = body
    .last()
    .and_then(|entry| entry.get("id"))
    .and_then(Value::as_str)
    .map(str::to_string);
  Ok(SessionExportData {
    header,
    entries: body,
    leaf_id,
    system_prompt: None,
    tools: None,
  })
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;
  use eukhe_chord::context::BACKGROUND_CONTEXT;
  use std::io::Write;

  pub(crate) fn embedded_data(html: &str) -> Value {
    let marker = "session-data\" type=\"application/json\">";
    let start = html.find(marker).expect("session data element");
    let blob = html[start + marker.len()..]
      .split('<')
      .next()
      .expect("script end");
    serde_json::from_slice(
      &base64::engine::general_purpose::STANDARD
        .decode(blob.trim())
        .expect("valid base64"),
    )
    .expect("valid json")
  }

  fn fixture_session(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("fixture-session.jsonl");
    let mut file = std::fs::File::create(&path).expect("create fixture");
    writeln!(
            file,
            r#"{{"type":"session","id":"sess-1","version":3,"timestamp":"2026-01-01T00:00:00.000Z","cwd":"/tmp"}}"#
        )
        .expect("write header");
    writeln!(
            file,
            r#"{{"type":"message","id":"e1","parentId":null,"timestamp":"2026-01-01T00:00:01.000Z","message":{{"role":"user","content":"hello"}}}}"#
        )
        .expect("write user message");
    writeln!(
            file,
            r#"{{"type":"message","id":"e2","parentId":"e1","timestamp":"2026-01-01T00:00:02.000Z","message":{{"role":"assistant","content":[{{"type":"text","text":"hi there"}}]}}}}"#
        )
        .expect("write assistant message");
    path
  }

  #[tokio::test]
  async fn export_from_path_shape() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let session = fixture_session(dir.path());
    let out = dir.path().join("out.html");
    let returned = export_from_path(
      &session,
      Some(out.to_str().unwrap()),
      &eukhe_theme::Palette::default_theme(crate::resources::theme_rules::THEME_RULES),
      &BACKGROUND_CONTEXT,
    )
    .await
    .expect("export");
    assert_eq!(returned, out.to_string_lossy());
    let html = std::fs::read_to_string(&out).expect("read export");
    assert!(html.contains("Session Export"));
    assert!(html.contains("--accent: #d4af5d;"));
    assert!(html.contains("marked.min.js") || html.contains("marked"));
    let data = embedded_data(&html);
    assert_eq!(data["header"]["type"], "session");
    assert_eq!(data["header"]["id"], "sess-1");
    assert_eq!(data["entries"].as_array().map(Vec::len), Some(2));
    assert_eq!(data["entries"][0]["message"]["role"], "user");
    assert_eq!(data["entries"][0]["message"]["content"], "hello");
    assert_eq!(data["entries"][1]["message"]["content"][0]["type"], "text");
    assert_eq!(data["leafId"], "e2");
    assert!(
      data.get("systemPrompt").is_none(),
      "absent sections are omitted: {data}"
    );
  }

  #[tokio::test]
  async fn default_output_name() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let session = fixture_session(dir.path());
    let cwd = tempfile::TempDir::new().expect("cwd");
    let previous = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(cwd.path()).expect("chdir");
    let returned = export_from_path(
      &session,
      None,
      &eukhe_theme::Palette::default_theme(crate::resources::theme_rules::THEME_RULES),
      &BACKGROUND_CONTEXT,
    )
    .await
    .expect("export");
    std::env::set_current_dir(previous).expect("restore cwd");
    assert_eq!(returned, "eukhe-session-fixture-session.html");
    assert!(cwd.path().join(&returned).exists());
  }

  #[tokio::test]
  async fn missing_input_file() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let error = export_from_path(
      &dir.path().join("nope.jsonl"),
      None,
      &eukhe_theme::Palette::default_theme(crate::resources::theme_rules::THEME_RULES),
      &BACKGROUND_CONTEXT,
    )
    .await
    .expect_err("missing file must fail");
    assert!(
      error.to_string().starts_with("File not found:"),
      "unexpected: {error}"
    );
  }

  #[tokio::test]
  async fn empty_legacy_file_errors_without_output() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let input = dir.path().join("empty.jsonl");
    std::fs::write(&input, "").expect("write empty session");
    let out = dir.path().join("out.html");
    let error = export_from_path(
      &input,
      Some(out.to_str().unwrap()),
      &eukhe_theme::Palette::default_theme(crate::resources::theme_rules::THEME_RULES),
      &BACKGROUND_CONTEXT,
    )
    .await
    .expect_err("an empty session must not export");
    assert_eq!(
      format!("{error:#}"),
      format!("Session has no entries to export: {}", input.display())
    );
    assert!(!out.exists(), "an empty export file was written");
  }

  #[test]
  fn a_registered_theme_exports() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let registered = dir.path().join("cli-theme.json");
    std::fs::write(
      &registered,
      include_str!("../../../../protocol/theme/tests/fixtures/dusk-apple-theme.json"),
    )
    .expect("write theme");
    let sources = eukhe_theme::ThemeSources {
      registered: vec![registered],
      custom_dir: Some(dir.path().join("agent").join("themes")),
      diagnostics: Vec::new(),
    };
    let resolved = sources.resolve("dusk-apple", crate::resources::theme_rules::THEME_RULES);
    assert_eq!(
      (resolved.palette.name(), resolved.warnings),
      ("dusk-apple", Vec::<String>::new())
    );
    let data = SessionExportData {
      header: serde_json::json!({"type": "session", "id": "s"}),
      entries: vec![],
      leaf_id: None,
      system_prompt: None,
      tools: None,
    };
    let out = dir.path().join("out.html");
    export_session_to_html(
      &data,
      &resolved.palette,
      &dir.path().join("s.jsonl"),
      Some(out.to_str().expect("utf-8")),
    )
    .expect("export");
    let html = std::fs::read_to_string(&out).expect("read export");
    assert_eq!(
      [
        html.contains("--accent: #c4a77d;"),
        html.contains("--text: #e9e4de;")
      ],
      [true, true]
    );
  }

  #[test]
  fn export_data_wire_keys() {
    let data = SessionExportData {
      header: serde_json::json!({"type": "session", "id": "s"}),
      entries: vec![],
      leaf_id: None,
      system_prompt: Some("the prompt".to_string()),
      tools: None,
    };
    let raw = serde_json::to_string(&data).expect("serialize");
    assert!(raw.contains("\"systemPrompt\":\"the prompt\""));
    assert!(raw.contains("\"leafId\":null"));
    assert!(!raw.contains("\"tools\""));
  }
}
