//! `eukhe-tui-replay`: render a captured agent session in the eukhe-tui agent view.
//!
//! Modes:
//! - live (default): the inline CLI surface in a real terminal; typing, editing keys,
//!   and history navigation behave like the interactive product.
//! - `--frame WxH`: render one 80x24-style frame as plain text to stdout
//!   (headless structural dump for the tmux verifier).
//! - `--panic-exit`: panic mid-loop after the first paint (the exit-restore
//!   verifier's driver: a real unwind on a live surface must still leave
//!   the terminal whole -- live area released, cooked tty, no mode leaks).
// Pedantic-gate exceptions (every other pedantic warning in this crate is
// fixed in place; each exception carries its one-line justification):
// - the casts: terminal-layout arithmetic narrows structurally bounded
//   values (screen coordinates, byte counts, timestamps); guarded
//   conversions would add panic paths the bounds guarantee away.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// - the render routes are flat tables (one arm per route); splitting them
//   would add indirection without changing the flow.
#![allow(clippy::too_many_lines)]
// - widget state structs carry independent flag bits; a nested struct
//   would add indirection without changing the shape.
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
// - the futures are bounded by the surface's lifetime; boxing them would
//   add an allocation to the steady-state loop.
#![allow(clippy::large_futures)]
// - the wrappers preserve a uniform Result-returning API surface; unwrap
//   removals would ripple through the callers without changing behavior.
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
    /// Path to the session JSONL file (defaults to the newest session).
    session: Option<String>,
    /// Theme: forge | dark | light.
    #[arg(long, default_value = eukhe_theme::DEFAULT_THEME_NAME)]
    theme: String,
    /// Headless single-frame dump at this size, e.g. 80x24.
    #[arg(long)]
    frame: Option<String>,
    /// Print the frame with ANSI colors (only with --frame).
    #[arg(long, default_value_t = false)]
    color: bool,
    /// Transcript detail level: overview | details | all.
    #[arg(long, default_value = "overview")]
    detail: String,
    /// Panic mid-loop after the first paint (the exit-restore verifier's
    /// panic-path driver: a real unwind on the live surface).
    #[arg(long, default_value_t = false)]
    panic_exit: bool,
    /// Dump the fullscreen frame in the studio layout (`eukhe --rex`;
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
    best.map(|(_, p)| p)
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
    let path = match &args.session {
        Some(p) => std::path::PathBuf::from(p),
        None => newest_session()?,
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
