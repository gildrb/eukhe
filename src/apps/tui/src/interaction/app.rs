use crate::input::editor::{Editor, EditorEvent};
use crate::input::keys::key_event_to_id;
use crate::preferences::theme::Theme;
use crate::render::view::{AgentView, FrameStart};
use crate::terminal::inline_term::{InlineFrame, InlineTerminal};
use crate::transcript::session::{SessionEvent, SessionStream};
use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::terminal::{self};
use std::io::stdout;
use std::time::Duration;

pub struct AppOptions {
  pub theme: Theme,
  pub replay_delay_ms: u64,
  pub auto_exit_ms: Option<u64>,
  pub panic_after_frame: bool,
}

impl Default for AppOptions {
  fn default() -> Self {
    Self {
      theme: Theme::builtin(
        eukhe_theme::DEFAULT_THEME_NAME,
        crate::preferences::theme::detect_color_mode(),
      ),
      replay_delay_ms: 0,
      auto_exit_ms: None,
      panic_after_frame: false,
    }
  }
}

/// # Errors
pub fn run_app(
  stream: Box<dyn SessionStream>,
  options: &AppOptions,
  on_submit: Box<dyn FnMut(&str) + Send>,
) -> Result<()> {
  match run_app_surface(stream, options, on_submit) {
    Ok(()) => Ok(()),
    Err(error) => {
      crate::terminal::exit_restore::restore_terminal();
      Err(error)
    }
  }
}

fn run_app_surface(
  mut stream: Box<dyn SessionStream>,
  options: &AppOptions,
  mut on_submit: Box<dyn FnMut(&str) + Send>,
) -> Result<()> {
  crossterm::style::force_color_output(true);
  let _surface_restore = crate::terminal::exit_restore::SurfaceRestore::armed();
  terminal::enable_raw_mode()?;
  eukhe_platform::terminal::restart_output();
  crate::terminal::enhanced_keys::enable(&mut std::io::stdout())?;
  let (width, height) = terminal::size()?;
  let mut term = InlineTerminal::new(width, height);

  let theme = options.theme.clone();
  let mut view = AgentView::new(theme);
  view.previews.enable();
  let mut running = true;
  let start = std::time::Instant::now();
  let mut stream_ended = false;

  loop {
    if !stream_ended {
      match stream.poll()? {
        SessionEvent::Item(item) => {
          if let crate::transcript::session::TranscriptItem::ModelChange { provider, model_id } =
            &item
          {
            view.chrome.model_id = Some(model_id.clone());
            view.chrome.model_provider = Some(provider.clone());
          }
          view.push(item);
          if options.replay_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(options.replay_delay_ms));
          }
        }
        SessionEvent::End => stream_ended = true,
      }
    }

    let (_w, h) = crossterm::terminal::size()?;
    view.set_terminal_rows(h);
    draw(&mut term, &mut view)?;
    let _shown = show_rejection(&mut view);
    assert!(
      !options.panic_after_frame,
      "eukhe-tui-replay: --panic-exit reached"
    );

    let timeout = Duration::from_millis(if stream_ended { 50 } else { 5 });
    if crossterm::event::poll(timeout)? {
      match crossterm::event::read()? {
        Event::Key(key) => {
          handle_key(&mut view, key, &mut running, &mut *on_submit);
        }
        Event::Paste(text) => {
          view.editor.handle_paste(&text);
        }
        Event::Resize(..) => view.note_resize(),
        Event::FocusGained | Event::FocusLost | Event::Mouse(_) => {}
      }
    }
    view.editor.materialize_autocomplete();
    let _ = view.editor.take_events();

    if let Some(ms) = options.auto_exit_ms {
      if start.elapsed() >= Duration::from_millis(ms) {
        running = false;
      }
    }
    if !running && stream_ended {
      break;
    }
    if !stream_ended {
      continue;
    }
    if !running {
      break;
    }
  }

  term.release(&mut stdout())?;
  crate::terminal::exit_restore::restore_terminal();
  Ok(())
}

fn handle_key(
  view: &mut AgentView,
  key: KeyEvent,
  running: &mut bool,
  on_submit: &mut dyn FnMut(&str),
) {
  if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
    if view.editor.is_showing_autocomplete() {
      view.editor.cancel_autocomplete();
      return;
    }
    *running = false;
    return;
  }
  if key.code == KeyCode::Char('d') && key.modifiers.contains(KeyModifiers::CONTROL) {
    *running = false;
    return;
  }
  if key.code == KeyCode::Esc {
    if !view.editor.dismiss_prediction() {
      view.editor.cancel_autocomplete();
    }
    return;
  }
  if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
    view.cycle_detail();
    return;
  }
  let Some(id) = key_event_to_id(&key) else {
    return;
  };
  view.editor.handle_input(&id);
  dispatch_events(&mut view.editor, on_submit);
}

pub fn dispatch_events(editor: &mut Editor, on_submit: &mut dyn FnMut(&str)) {
  for ev in editor.take_events() {
    match ev {
      EditorEvent::Submitted(text) => {
        editor.add_to_history(&text);
        on_submit(&text);
      }
      EditorEvent::Changed(_)
      | EditorEvent::AutocompleteToggled(_)
      | EditorEvent::ClipboardWrite(_) => {}
    }
  }
}

fn paint_frame(
  term: &mut InlineTerminal,
  view: &AgentView,
  width: u16,
  height: u16,
  history: &[crate::Line],
  live: &[crate::Line],
  cursor: Option<crate::terminal::inline_term::LiveCursor>,
) -> Result<()> {
  term.set_height(height);
  term.set_width(width);
  term.set_cursor_visible(view.show_hardware_cursor);
  let mut out = stdout().lock();
  let _painted = term.paint(
    &mut out,
    InlineFrame {
      history,
      live,
      cursor,
    },
  )?;
  Ok(())
}

pub(crate) fn draw(term: &mut InlineTerminal, view: &mut AgentView) -> Result<()> {
  let (width, height) = terminal::size()?;
  let frame = view.compose(usize::from(width), usize::from(height));
  paint_frame(
    term,
    view,
    width,
    height,
    &frame.history,
    &frame.live,
    frame.cursor,
  )
}

pub(crate) fn show_rejection(view: &mut AgentView) -> bool {
  let Some(rejection) = crate::terminal::inline_term::take_rejection() else {
    return false;
  };
  view
    .toasts
    .push(format!("Screen update not shown: {}", rejection.message));
  true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paint {
  Changed,
  Full,
}

pub(crate) fn draw_fullscreen(
  term: &mut InlineTerminal,
  view: &mut AgentView,
  paint: Paint,
) -> Result<()> {
  let (width, height) = terminal::size()?;
  let frame = view.compose_fullscreen(usize::from(width), usize::from(height));
  if paint == Paint::Full || frame.start != FrameStart::Continue {
    let mut out = stdout().lock();
    crate::terminal::screen_mode::clear_for_repaint(&mut out)?;
    *term = InlineTerminal::new(width, height);
  }
  paint_frame(term, view, width, height, &[], &frame.live, frame.cursor)
}

pub(crate) fn plain_row(line: &crate::Line) -> String {
  let mut text = String::new();
  for span in crate::render::soft_wrap::content(line) {
    if !crate::terminal::osc133::markers_only(&span.content) {
      crate::render::hyperlinks::append_without_osc8(&mut text, &span.content);
    }
  }
  text
}

pub fn render_frame_text(view: &mut AgentView, width: u16, height: u16) -> Vec<String> {
  let frame = view.compose(usize::from(width), usize::from(height));
  frame
    .history
    .iter()
    .chain(&frame.live)
    .map(plain_row)
    .collect()
}
