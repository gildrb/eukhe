//! Terminal app: crossterm event loop driving an [`AgentView`] against a
//! [`SessionStream`] (the replay verifier binary), and the one chat paint
//! both it and the interactive surface use.

use crate::editor::{Editor, EditorEvent};
use crate::inline_term::{InlineFrame, InlineTerminal};
use crate::keys::key_event_to_id;
use crate::session::{SessionEvent, SessionStream};
use crate::theme::Theme;
use crate::view::{AgentView, FrameStart};
use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::terminal::{self};
use std::io::stdout;
use std::time::Duration;

pub struct AppOptions {
    pub theme: Theme,
    /// Replay delay per entry while streaming history (ms). 0 = instant load.
    pub replay_delay_ms: u64,
    /// Auto-exit after this many ms of runtime (headless verification).
    pub auto_exit_ms: Option<u64>,
    /// Panic after the first paint (the exit-restore verifier's panic-path
    /// driver: a real unwind on the live surface must still leave the
    /// terminal whole).
    pub panic_after_frame: bool,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self {
            theme: Theme::builtin(
                eukhe_theme::DEFAULT_THEME_NAME,
                crate::theme::detect_color_mode(),
            ),
            replay_delay_ms: 0,
            auto_exit_ms: None,
            panic_after_frame: false,
        }
    }
}

/// Run the view against a session stream until the stream ends and the user
/// exits. `on_submit` receives editor submissions (unused in replay mode).
///
/// Every error return funnels through the one exit restore: an early `?`
/// after the mount (a stream read, a draw failure) must not hand the shell
/// a terminal still in TUI state.
///
/// # Errors
///
/// Returns `Err` when the surface fails to mount or the replay loop fails
/// (raw-mode enable, a stream read, or a draw); the exit restore runs
/// first, so the shell never keeps a TUI-state terminal.
pub fn run_app(
    stream: Box<dyn SessionStream>,
    options: &AppOptions,
    on_submit: Box<dyn FnMut(&str) + Send>,
) -> Result<()> {
    match run_app_surface(stream, options, on_submit) {
        Ok(()) => Ok(()),
        Err(error) => {
            crate::exit_restore::restore_terminal();
            Err(error)
        }
    }
}

fn run_app_surface(
    mut stream: Box<dyn SessionStream>,
    options: &AppOptions,
    mut on_submit: Box<dyn FnMut(&str) + Send>,
) -> Result<()> {
    // The TS theme emits raw ANSI color codes regardless of NO_COLOR; match
    // that so the same terminal renders the same frames either way.
    crossterm::style::force_color_output(true);
    // A panic anywhere between the mount below and the deliberate
    // teardown must still hand the terminal back whole (the same
    // unwind-guard contract the session surface arms).
    let _surface_restore = crate::exit_restore::SurfaceRestore::armed();
    // A pending Ctrl+S stop must lift before the first frame: Linux lifts
    // it when the raw write's `cfmakeraw` clears IXON, xnu does not, so
    // the explicit lift follows the raw write (see the flow e2e's launch
    // route).
    terminal::enable_raw_mode()?;
    eukhe_types::platform::terminal::restart_output();
    // The replay surface owns the same enhanced-key modes as the session
    // (TS `ProcessTerminal.start`): bracketed pastes arrive as one chunk.
    crate::enhanced_keys::enable(&mut std::io::stdout())?;
    let (width, height) = terminal::size()?;
    let mut term = InlineTerminal::new(width, height);

    let theme = options.theme.clone();
    let mut view = AgentView::new(theme);
    let mut running = true;
    let start = std::time::Instant::now();
    let mut stream_ended = false;

    loop {
        // Drain stream events.
        if !stream_ended {
            match stream.poll()? {
                SessionEvent::Item(item) => {
                    if let crate::session::TranscriptItem::ModelChange { provider, model_id } =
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
        // The verifier's panic driver: the unwind must cross the live
        // surface's unwind guard, not the already-restored exit.
        assert!(
            !options.panic_after_frame,
            "eukhe-tui-replay: --panic-exit reached"
        );

        // Input.
        let timeout = Duration::from_millis(if stream_ended { 50 } else { 5 });
        if crossterm::event::poll(timeout)? {
            match crossterm::event::read()? {
                Event::Key(key) => {
                    handle_key(&mut view, key, &mut running, &mut *on_submit);
                }
                Event::Paste(text) => {
                    view.editor.handle_paste(&text);
                }
                // A resize keeps the scrollback: the inline terminal
                // redraws only its live area at the new width.
                Event::Resize(..) => view.note_resize(),
                Event::FocusGained | Event::FocusLost | Event::Mouse(_) => {}
            }
        }
        // Materialize once per loop turn: a parked request resolves
        // right after its key, and a background `@` search lands on a
        // quiet turn the same way the interactive loop's input-idle
        // tick resolves it (`Editor::materialize_autocomplete`).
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
    crate::exit_restore::restore_terminal();
    Ok(())
}

fn handle_key(
    view: &mut AgentView,
    key: KeyEvent,
    running: &mut bool,
    on_submit: &mut dyn FnMut(&str),
) {
    // App-level bindings (coding-agent keybindings.ts):
    // ctrl+c exits the app shell in replay mode; escape cancels autocomplete.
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
        view.editor.cancel_autocomplete();
        return;
    }
    if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
        // Ctrl+O cycles conversation detail (TS `app.tools.expand`):
        // overview -> details -> all -> overview.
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
            // This minimal harness owns no terminal clipboard channel;
            // the full session UI (session_ui.rs) performs the copy.
            EditorEvent::Changed(_)
            | EditorEvent::AutocompleteToggled(_)
            | EditorEvent::ClipboardWrite(_) => {}
        }
    }
}

/// Write one composed frame through the inline terminal: the terminal's
/// size and the view's cursor visibility sync first, then the frame's
/// history rows and live area. Both surfaces paint through here, so the
/// order (size, cursor, paint) is stated once.
fn paint_frame(
    term: &mut InlineTerminal,
    view: &AgentView,
    width: u16,
    height: u16,
    history: &[crate::Line],
    live: &[crate::Line],
    cursor: Option<crate::inline_term::LiveCursor>,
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

/// Paint one chat frame through the inline terminal. No frame clears the
/// screen or the scrollback: a width change redraws only the live area,
/// and a new transcript starts below a separator row.
/// The hardware cursor moves to the editor caret every frame (IME
/// candidate windows anchor there) and shows only under
/// `showHardwareCursor`. A frame the off-screen check rejects is not
/// written; the rejection waits in `inline_term::take_rejection`.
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

/// Take the frame the off-screen check last rejected (any surface; the
/// writer already logged it) and show it to the user as a toast.
/// Returns whether there was one.
pub(crate) fn show_rejection(view: &mut AgentView) -> bool {
    let Some(rejection) = crate::inline_term::take_rejection() else {
        return false;
    };
    view.toasts
        .push(format!("Screen update not shown: {}", rejection.message));
    true
}

/// How much of the screen a fullscreen frame rewrites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paint {
    /// Only the rows that changed.
    Changed,
    /// Clear the screen and paint every row (the screen was just
    /// entered).
    Full,
}

/// Paint one fullscreen chat frame (exactly the terminal's height) into
/// the alternate screen. A full paint or a frame that does not continue
/// the last one (a resize, a changed shape, a new transcript) clears the
/// screen and paints every row; the alternate screen has no scrollback.
pub(crate) fn draw_fullscreen(
    term: &mut InlineTerminal,
    view: &mut AgentView,
    paint: Paint,
) -> Result<()> {
    let (width, height) = terminal::size()?;
    let frame = view.compose_fullscreen(usize::from(width), usize::from(height));
    if paint == Paint::Full || frame.start != FrameStart::Continue {
        let mut out = stdout().lock();
        crate::screen_mode::clear_for_repaint(&mut out)?;
        *term = InlineTerminal::new(width, height);
    }
    paint_frame(term, view, width, height, &[], &frame.live, frame.cursor)
}

/// One row as plain text: styling, the soft-wrap marker, OSC 133 zone
/// markers, and OSC 8 hyperlinks stripped.
pub(crate) fn plain_row(line: &crate::Line) -> String {
    let mut stripped = crate::soft_wrap::content(line).to_vec();
    crate::osc133::strip(&mut stripped);
    crate::hyperlinks::strip_osc8(&mut stripped);
    stripped.iter().map(|s| s.content.as_str()).collect()
}

/// Compose one frame as plain text (headless structural dump used by the
/// tmux verifier and diff tests): the history rows the frame commits,
/// then the live area. A fresh view's first frame carries the whole
/// transcript.
pub fn render_frame_text(view: &mut AgentView, width: u16, height: u16) -> Vec<String> {
    let frame = view.compose(usize::from(width), usize::from(height));
    frame
        .history
        .iter()
        .chain(&frame.live)
        .map(plain_row)
        .collect()
}
