use super::headless::WaitFor;
use super::{
  mpsc, terminal, AgentView, Duration, ExitGuard, HeadlessStep, InteractiveOptions, KeyEvent,
  Result, SessionUi, UiInput, UiMode,
};
use crate::terminal::screen_mode::ScreenMode;

fn typed_keys(text: &str) -> impl Iterator<Item = KeyEvent> + '_ {
  use crossterm::event::{KeyCode, KeyModifiers};
  text.chars().map(|c| {
    let code = match c {
      '\n' | '\r' => KeyCode::Enter,
      '\t' => KeyCode::Tab,
      other => KeyCode::Char(other),
    };
    KeyEvent::new(code, KeyModifiers::NONE)
  })
}

pub(super) fn resize_view(view: &mut AgentView) {
  if let Ok((_, height)) = terminal::size() {
    view.set_terminal_rows(height);
  }
  view.note_resize();
}

fn mouse_input(mouse: crossterm::event::MouseEvent) -> UiInput {
  crate::terminal::screen_mode::wheel_scroll(mouse).map_or(UiInput::Mouse(mouse), |direction| {
    UiInput::Scroll(crate::render::view::ScrollRequest::wheel(direction))
  })
}

pub(super) fn apply_startup_chrome(view: &mut AgentView, options: &InteractiveOptions) {
  view.chrome.version.clone_from(&options.version);
  view.chrome.cwd = options.cwd.to_string_lossy().to_string();
  view.chrome.tray_depth = options.session_rlm_depth;
  view.chrome.activity = Some(crate::status::chrome::ActivityDock::default());
}

pub(super) async fn check_tmux_keyboard_setup() -> Option<String> {
  if std::env::var("TMUX").is_err() {
    return None;
  }
  let query = |option: &'static str| async move {
    tokio::time::timeout(
      Duration::from_secs(2),
      tokio::task::spawn_blocking(move || {
        std::process::Command::new("tmux")
          .args(["show", "-gv", option])
          .stdin(std::process::Stdio::null())
          .stdout(std::process::Stdio::piped())
          .stderr(std::process::Stdio::null())
          .output()
      }),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(Result::ok)
    .and_then(|output| {
      if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
      } else {
        None
      }
    })
  };
  let extended_keys = query("extended-keys").await?;
  if extended_keys != "on" && extended_keys != "always" {
    return Some(
            "tmux extended-keys is off. Modified Enter keys may not work. Add `set -g extended-keys on` to ~/.tmux.conf and restart tmux.".to_string(),
        );
  }
  None
}

pub(super) enum Renderer {
  Terminal {
    term: crate::terminal::inline_term::InlineTerminal,
    shown: Option<ScreenMode>,
    ui_tx: mpsc::UnboundedSender<UiInput>,
    exit_guard: ExitGuard,
  },
  Headless {
    width: u16,
    height: u16,
    history: Vec<String>,
    frames: Vec<String>,
    frame_gate: bool,
  },
}

struct TerminalHandoff<'a> {
  term: &'a mut crate::terminal::inline_term::InlineTerminal,
  shown: &'a mut Option<ScreenMode>,
  view: &'a mut AgentView,
}

fn enable_raw_input() -> Result<()> {
  terminal::enable_raw_mode()?;
  eukhe_platform::terminal::restart_output();
  Ok(())
}

fn session_terminal(view: &mut AgentView) -> Result<crate::terminal::inline_term::InlineTerminal> {
  let (width, height) = terminal::size()?;
  view.set_terminal_rows(height);
  Ok(crate::terminal::inline_term::InlineTerminal::new(
    width, height,
  ))
}

impl crate::terminal::suspend::SuspendTerminal for TerminalHandoff<'_> {
  fn stop(&mut self) -> Result<()> {
    let mut out = std::io::stdout();
    let _ = crate::terminal::enhanced_keys::disable(&mut out);
    if !crate::terminal::screen_mode::leave_alt_screen(&mut out) {
      self.term.release(&mut out)?;
    }
    *self.shown = None;
    crate::terminal::exit_restore::terminal_release_tail(&mut out);
    Ok(())
  }

  fn resume(&mut self) -> Result<()> {
    enable_raw_input()?;
    crate::terminal::enhanced_keys::enable(&mut std::io::stdout())?;
    *self.term = session_terminal(self.view)?;
    Ok(())
  }
}

pub(super) async fn hand_terminal_to_requests(
  session: &mut SessionUi,
  view: &mut AgentView,
  renderer: &mut Renderer,
) {
  use crate::terminal::suspend::{SuspendSignals, SuspendTerminal};
  let suspend = session.take_suspend_request();
  let Renderer::Terminal {
    term,
    shown,
    ui_tx,
    exit_guard,
    ..
  } = renderer
  else {
    let _ = session.take_external_editor_request();
    return;
  };
  let mut handoff = TerminalHandoff { term, shown, view };
  if suspend {
    if let Err(error) = crate::terminal::suspend::suspend_cycle(
      &mut crate::terminal::suspend::ProcessSignals,
      &mut handoff,
    ) {
      session.error_row(&format!("{error:#}"), handoff.view);
      let _ = handoff.resume();
    }
  }
  let Some(command) = session.take_external_editor_request() else {
    return;
  };
  let (ui_tx, exit_guard) = (ui_tx.clone(), exit_guard.clone());
  crate::input::events::stop_reader();
  let mut signals = crate::terminal::suspend::ProcessSignals;
  let stopped = signals.ignore_sigint().and_then(|()| handoff.stop());
  let outcome = match stopped {
    Ok(()) => {
      crate::input::external_editor::edit(&command, &handoff.view.editor.get_expanded_text()).await
    }
    Err(error) => Err(error),
  };
  let _ = signals.restore_sigint();
  if let Err(error) = handoff.resume() {
    session.error_row(&format!("{error:#}"), view);
  }
  spawn_session_reader(ui_tx, exit_guard);
  session.apply_external_editor_outcome(outcome, view);
}

fn spawn_session_reader(ui_tx: mpsc::UnboundedSender<UiInput>, exit_guard: ExitGuard) {
  use crate::input::events::ReaderInput::{BurstPaste, Event};
  use crossterm::event::Event as TerminalEvent;
  crate::input::events::spawn_paste_aware_reader(move |input| {
    let input = match input {
      Event(TerminalEvent::Key(key)) => {
        exit_guard.observe_key(&key);
        UiInput::Key(key)
      }
      BurstPaste(text) | Event(TerminalEvent::Paste(text)) => UiInput::Paste(text),
      Event(TerminalEvent::Resize(..)) => UiInput::Resize,
      Event(TerminalEvent::Mouse(mouse)) => mouse_input(mouse),
      Event(TerminalEvent::FocusGained | TerminalEvent::FocusLost) => return true,
    };
    ui_tx.send(input).is_ok()
  });
}

impl Renderer {
  pub(super) fn setup(
    ui: UiMode,
    ui_tx: mpsc::UnboundedSender<UiInput>,
    exit_guard: ExitGuard,
    surface_mounted: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    view: &mut AgentView,
  ) -> Result<Renderer> {
    match ui {
      UiMode::Terminal => {
        enable_raw_input()?;
        view.previews.enable();
        surface_mounted.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::terminal::enhanced_keys::enable(&mut std::io::stdout())?;
        spawn_session_reader(ui_tx.clone(), exit_guard.clone());
        Ok(Renderer::Terminal {
          term: session_terminal(view)?,
          shown: None,
          ui_tx,
          exit_guard,
        })
      }
      UiMode::Headless(plan) => {
        view.set_terminal_rows(plan.height);
        let steps = plan.steps;
        let frame_gate = steps
          .iter()
          .any(|step| matches!(step, HeadlessStep::FrameGate));
        tokio::spawn(async move {
          for step in steps {
            let input = match step {
              HeadlessStep::Submit(text) => UiInput::Submit(text),
              HeadlessStep::SubmitAndSettle { text, timeout_ms } => {
                UiInput::SubmitAndSettle { text, timeout_ms }
              }
              HeadlessStep::Type(text) => {
                for key in typed_keys(&text) {
                  if ui_tx.send(UiInput::Key(key)).is_err() {
                    return;
                  }
                }
                continue;
              }
              HeadlessStep::Paste(text) => UiInput::Paste(text),
              HeadlessStep::SettleIdle => UiInput::SettleIdle,
              HeadlessStep::WaitIdle { timeout_ms } => UiInput::Wait {
                condition: WaitFor::Idle,
                timeout_ms,
              },
              HeadlessStep::WaitRender { needle, timeout_ms } => UiInput::Wait {
                condition: WaitFor::Render(needle),
                timeout_ms,
              },
              HeadlessStep::WaitGone { needle, timeout_ms } => UiInput::Wait {
                condition: WaitFor::Gone(needle),
                timeout_ms,
              },
              HeadlessStep::WaitMs(ms) => {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                continue;
              }
              HeadlessStep::Key(key) => UiInput::Key(key),
              HeadlessStep::Mouse(mouse) => mouse_input(mouse),
              HeadlessStep::FrameGate => continue,
            };
            if ui_tx.send(input).is_err() {
              return;
            }
          }
          let _ = ui_tx.send(UiInput::HeadlessDone);
        });
        Ok(Renderer::Headless {
          width: plan.width,
          height: plan.height,
          history: Vec::new(),
          frames: Vec::new(),
          frame_gate,
        })
      }
    }
  }

  pub(super) fn is_terminal(&self) -> bool {
    matches!(self, Renderer::Terminal { .. })
  }

  pub(super) fn frame_gated(&self) -> bool {
    match self {
      Renderer::Terminal { .. } => true,
      Renderer::Headless { frame_gate, .. } => *frame_gate,
    }
  }

  pub(super) fn draw(&mut self, view: &mut AgentView) -> Result<()> {
    let Renderer::Terminal { term, shown, .. } = self else {
      return Ok(());
    };
    let mode = view.screen_mode;
    let changed = *shown != Some(mode);
    match mode {
      ScreenMode::Inline => {
        if changed {
          let mut out = std::io::stdout().lock();
          let (width, height) = terminal::size()?;
          if crate::terminal::screen_mode::leave_alt_screen(&mut out) {
            *term = crate::terminal::inline_term::InlineTerminal::new(width, height);
          }
          *shown = Some(mode);
        }
        crate::interaction::app::draw(term, view)
      }
      ScreenMode::Fullscreen => {
        let mut paint = crate::interaction::app::Paint::Changed;
        if changed {
          let mut out = std::io::stdout().lock();
          let _size = terminal::size()?;
          if *shown == Some(ScreenMode::Inline) {
            term.clear_live(&mut out)?;
          }
          crate::terminal::screen_mode::enter_alt_screen(&mut out)?;
          *shown = Some(mode);
          paint = crate::interaction::app::Paint::Full;
        }
        crate::interaction::app::draw_fullscreen(term, view, paint)
      }
    }
  }

  pub(super) fn paint(&mut self, session: &mut SessionUi, view: &mut AgentView) -> Result<()> {
    session.dirty = false;
    let Renderer::Headless {
      width,
      height,
      history,
      frames,
      ..
    } = self
    else {
      return self.draw(view);
    };
    let (width, height) = (usize::from(*width), usize::from(*height));
    let text = match view.screen_mode {
      ScreenMode::Inline => {
        let frame = view.compose(width, height);
        history.extend(frame.history.iter().map(crate::interaction::app::plain_row));
        let mut text = history.join("\n");
        for row in &frame.live {
          if !text.is_empty() {
            text.push('\n');
          }
          text.push_str(&crate::interaction::app::plain_row(row));
        }
        text
      }
      ScreenMode::Fullscreen => {
        history.clear();
        let frame = view.compose_fullscreen(width, height);
        let rows: Vec<String> = frame
          .live
          .iter()
          .map(crate::interaction::app::plain_row)
          .collect();
        rows.join("\n")
      }
    };
    if frames.last().map(String::as_str) != Some(text.as_str()) {
      frames.push(text);
    }
    Ok(())
  }

  pub(super) fn headless_frames(&self) -> Option<&[String]> {
    match self {
      Renderer::Headless { frames, .. } => Some(frames),
      Renderer::Terminal { .. } => None,
    }
  }

  pub(super) fn finish(self, handoff: SurfaceExit, view: &AgentView) -> Vec<String> {
    let ending = matches!(handoff, SurfaceExit::Process);
    if ending && self.is_terminal() {
      crate::terminal::enhanced_keys::release_for_exit();
    }
    crate::input::events::request_reader_stop();
    let fullscreen_shown = ending
      && matches!(
        &self,
        Renderer::Terminal {
          shown: Some(ScreenMode::Fullscreen),
          ..
        }
      )
      && crate::terminal::screen_mode::leave_alt_screen(&mut std::io::stdout());
    if ending {
      crate::terminal::enhanced_keys::drain(&mut std::io::stdout());
    } else {
      crate::terminal::enhanced_keys::drain_for_handoff(&mut std::io::stdout());
    }
    let _ = crate::terminal::enhanced_keys::disable(&mut std::io::stdout());
    match self {
      Renderer::Terminal {
        mut term, shown, ..
      } => {
        let mut out = std::io::stdout();
        if ending {
          if fullscreen_shown {
            let (width, height) = terminal::size().unwrap_or((80, 24));
            let _ = print_transcript(view, width, height, &mut out);
          } else {
            let _ = term.release(&mut out);
          }
          crate::terminal::exit_restore::terminal_release_tail(&mut out);
        } else if shown != Some(ScreenMode::Fullscreen) {
          let _ = term.clear_live(&mut out);
        }
        Vec::new()
      }
      Renderer::Headless { frames, .. } => frames,
    }
  }
}

pub(super) fn print_transcript(
  view: &AgentView,
  width: u16,
  height: u16,
  out: &mut impl std::io::Write,
) -> std::io::Result<()> {
  let rows = view.render_history(usize::from(width));
  let mut term = crate::terminal::inline_term::InlineTerminal::new(width, height);
  let _painted = term.paint(
    out,
    crate::terminal::inline_term::InlineFrame {
      history: &rows,
      live: &[],
      cursor: None,
    },
  )?;
  term.release(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SurfaceExit {
  Process,
  Handoff,
}

pub(super) const SPINNER_INTERVAL_MS: u128 = 80;

pub(super) fn next_spinner_deadline(
  started: std::time::Instant,
  now: std::time::Instant,
) -> std::time::Instant {
  let into_phase = now.duration_since(started).as_millis() % SPINNER_INTERVAL_MS;
  now + Duration::from_millis((SPINNER_INTERVAL_MS - into_phase) as u64)
}

#[cfg(test)]
mod tests;
