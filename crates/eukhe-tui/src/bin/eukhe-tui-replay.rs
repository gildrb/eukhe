#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
#![allow(clippy::large_futures)]
#![allow(clippy::unnecessary_wraps)]

use anyhow::{Context, Result};
use clap::Parser;
use eukhe_tui::app::{render_frame_text, run_app, AppOptions};
use eukhe_tui::session::{JsonlSessionStream, SessionStream, TranscriptItem};
use eukhe_tui::theme::{detect_color_mode, ColorMode, Theme};
use eukhe_tui::theme_catalog::resolve_theme;
use eukhe_tui::view::AgentView;

#[derive(Parser, Debug)]
#[command(name = "eukhe-tui-replay", about = "Replay a eukhe session in the TUI")]
struct Args {
  session: Option<String>,
  #[arg(long, default_value = eukhe_theme::DEFAULT_THEME_NAME)]
  theme: String,
  #[arg(long)]
  frame: Option<String>,
  #[arg(long, default_value_t = false)]
  color: bool,
  #[arg(long, default_value = "overview")]
  detail: String,
  #[arg(long, default_value_t = false)]
  panic_exit: bool,
  /// Dump the fullscreen frame in the studio layout (`eukhe --studio`;
  /// only with --frame).
  #[arg(long, default_value_t = false)]
  studio: bool,
}

fn newest_session() -> Result<std::path::PathBuf> {
  let dir = eukhe_types::platform::home_dir()
    .context("home directory not found (HOME)")?
    .join(".eukhe/sessions");
  let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
  for entry in std::fs::read_dir(&dir)? {
    let entry = entry?;
    let path = entry.path();
    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
      continue;
    }
    let mtime = entry.metadata()?.modified()?;
    if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
      best = Some((mtime, path));
    }
  }
  best
    .map(|(_, p)| p)
    .context("no session files found in ~/.eukhe/sessions")
}

fn main() -> Result<()> {
  let raw_args: Vec<String> = std::env::args().collect();
  if let Some(code) =
    eukhe_tui::tty_pane::run_helper_if_requested(raw_args.get(1..).unwrap_or_default())
  {
    std::process::exit(code);
  }
  let args = Args::parse_from(raw_args);
  let path = if let Some(p) = &args.session {
    std::path::PathBuf::from(p)
  } else {
    newest_session()?
  };
  let stream = JsonlSessionStream::from_path(&path)?;
  let detail = eukhe_tui::chat::Detail::from_wire_name(&args.detail);
  // A builtin theme: an unknown name is a usage error here, not a
  // fallback (the verifier must render what it was asked to).
  let builtin_theme = |mode: ColorMode| -> Result<Theme> {
    let resolved = resolve_theme(&eukhe_theme::ThemeSources::default(), &args.theme, mode);
    if resolved.warnings.is_empty() {
      Ok(resolved.theme)
    } else {
      anyhow::bail!("{}", resolved.warnings.join("; "))
    }
  };

  if let Some(size) = &args.frame {
    let (w, h) = size
      .split_once('x')
      .and_then(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)))
      .context("--frame expects WxH, e.g. 80x24")?;
    let theme = builtin_theme(ColorMode::TrueColor)?;
    let mut view = AgentView::new(theme);
    view.detail = detail;
    let mut stream: Box<dyn SessionStream> = Box::new(stream);
    while let eukhe_tui::session::SessionEvent::Item(item) = stream.poll()? {
      if let TranscriptItem::ModelChange { provider, model_id } = &item {
        view.chrome.model_id = Some(model_id.clone());
        view.chrome.model_provider = Some(provider.clone());
      }
      view.push(item);
    }
    if args.studio {
      view.layout = eukhe_tui::studio::Layout::Studio;
      view.screen_mode = eukhe_tui::screen_mode::ScreenMode::Fullscreen;
      let frame = view.compose_fullscreen(usize::from(w), usize::from(h));
      for row in &frame.live {
        let ansi = eukhe_tui::ansi::line_to_ansi(row);
        if args.color {
          println!("{ansi}\x1b[0m");
        } else {
          println!("{}", eukhe_tui::ansi::strip_ansi(&ansi));
        }
      }
      return Ok(());
    }
    for line in render_frame_text(&mut view, w, h) {
      println!("{line}");
    }
    let _ = &args.color;
    return Ok(());
  }

  let options = AppOptions {
    theme: builtin_theme(detect_color_mode())?,
    panic_after_frame: args.panic_exit,
    ..Default::default()
  };
  run_app(
    Box::new(stream),
    &options,
    Box::new(|text| {
      // In replay mode submissions print to the transcript as new user
      // turns would be queued; nothing is sent to a model.
      let _ = text;
    }),
  )
}
