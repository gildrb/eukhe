use super::headless::{settled_sequence, WaitFor};
use super::open_failure::{finish_failed_connect, finish_failed_open, OpenFailure};
use super::reconnect::{close_expired_recovery, retry_session_attach};
use super::render::{
  hand_terminal_to_requests, next_spinner_deadline, resize_view, SPINNER_INTERVAL_MS,
};
use super::{
  apply_startup_chrome, arm_shutdown_recovery, check_tmux_keyboard_setup, mpsc,
  request_refused_or_unreachable, AgentView, DaemonClient, DaemonClientEvent, DaemonLink, Duration,
  ExitGuard, Future, HeadlessSettle, Instant, InteractiveOptions, InteractiveOutcome, Pin,
  ReconnectConnect, ReconnectLoop, Renderer, Result, SessionReconnect, SessionSelection, SessionUi,
  SurfaceExit, UiInput, UiMode, VecDeque,
};
use crate::view::SelectionKey;
use anyhow::Context;
use std::path::Path;

/// The headless exit gate's settle bound: after the plan completes
/// ([`UiInput::HeadlessDone`]), the run must end within this much wall
/// clock. The gate has no other bound -- a settle member that never drains
/// (the `interactive_daemon_e2e` exit-gate wedge family: a submit/switch
/// round-trip race latching `turn_active` with the whole daemon trio
/// idle) parks the run in `Runtime::block_on` forever and eats a whole
/// CI job budget with no failure name. The bound converts that into an
/// attributable error naming the stuck member(s). Terminal runs never
/// arm it: `HeadlessDone` exists only on the headless harness, and the
/// gate is unreachable there (a live terminal ends the run on
/// `exit_requested`). The margin: green settles are milliseconds (the
/// suite's 32-test green wall is ~15s; the last submit's own ack bound
/// is 10s), so 60s is a settle that went wrong, never a slow green.
const HEADLESS_SETTLE_TIMEOUT_MS: u64 = 60_000;

/// TS `TUI.MIN_RENDER_INTERVAL_MS`: the frame scheduler's minimum spacing
/// between renders (every state change in the window coalesces into the
/// next frame, capping the render rate at ~60fps however fast the stream
/// delivers).
const MIN_RENDER_INTERVAL: Duration = Duration::from_millis(16);
/// The input-idle window the quiet tick waits out before materializing
/// parked work.
const QUIET_TICK_INTERVAL: Duration = Duration::from_millis(50);
/// The background activity lanes' poll cadence (the bash-activity poll and
/// the factory/workflow lane share it).
const ACTIVITY_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Both the opening echo and the attached surface coalesce dirty frames
/// until the next permitted paint. An immediate draw also satisfies any
/// outstanding wake; the loop re-arms work that remains.
#[derive(Default)]
struct FrameClock {
  allowed_at: Option<Instant>,
  deadline: Option<Instant>,
}

impl FrameClock {
  fn ready(&mut self, now: Instant) -> bool {
    self.deadline = self.allowed_at.filter(|at| *at > now);
    self.deadline.is_none()
  }

  fn painted(&mut self, at: Instant) {
    self.allowed_at = Some(at + MIN_RENDER_INTERVAL);
    self.deadline = None;
  }
}

fn scroll_view(view: &mut AgentView, request: crate::view::ScrollRequest) {
  view.selection_wheel();
  view.scroll_viewport(request);
}

/// Push a warning row when `notice` is present and mark the view dirty.
fn push_warning_notice(session: &mut SessionUi, view: &mut AgentView, notice: Option<String>) {
  let Some(notice) = notice else {
    return;
  };
  view.push_entry(crate::chat::ChatEntry::Status {
    text: format!("Warning: {notice}"),
    kind: crate::chat::StatusKind::Warning,
  });
  session.dirty = true;
}

/// The run leaves for another surface in-process (the agents view, a
/// `/resume` selection) instead of exiting: the terminal changes owner, so
/// no final chat frame is painted and no process-exit deadline is armed.
fn handing_off(session: &SessionUi) -> bool {
  session.open_agents_view || session.pending_selection.is_some()
}

/// Fold every queued daemon frame into the session and view, applying the
/// first `event` the select woke on ahead of the rest of the queue. The
/// loop's two event paths share one order: the woken frame first, then
/// the batch -- a burst applies as one transcript pass instead of one
/// full re-layout per frame.
fn apply_event_batch(
  first: DaemonClientEvent,
  events: &mut mpsc::UnboundedReceiver<DaemonClientEvent>,
  session: &mut SessionUi,
  view: &mut AgentView,
) {
  session.apply_client_event(first, view);
  drain_events(events, session, view);
}

/// Fold every frame still queued on the event stream into the session and
/// view (the reader-death drain: no woken frame of its own).
fn drain_events(
  events: &mut mpsc::UnboundedReceiver<DaemonClientEvent>,
  session: &mut SessionUi,
  view: &mut AgentView,
) {
  while let Ok(event) = events.try_recv() {
    session.apply_client_event(event, view);
  }
}

/// The daemon writes command frames before their answers. Both a normal
/// batch and a reader death must finish recovery decisions before folding
/// the answers that were waiting on those frames.
async fn apply_deferred_prompts(
  notes: &mut Vec<crate::session_ui::PromptSubmitNote>,
  session: &mut SessionUi,
  view: &mut AgentView,
) -> Result<()> {
  for note in notes.drain(..) {
    session.apply_prompt_outcome(note, view).await?;
  }
  Ok(())
}

/// An absent source must not wake the surface. In particular a pending
/// timer must not restart merely because a different input won the select.
async fn when_armed<F: Future>(source: Option<F>) -> F::Output {
  if let Some(future) = source {
    future.await
  } else {
    std::future::pending().await
  }
}

async fn wake_at(deadline: Option<impl Into<tokio::time::Instant>>) {
  when_armed(deadline.map(|at| tokio::time::sleep_until(at.into()))).await;
}

fn lost_connection(session: &mut SessionUi, view: &mut AgentView) -> ReconnectLoop {
  session.note_as(
    "the daemon connection closed -- reconnecting...",
    crate::chat::StatusKind::Warning,
    view,
  );
  session.dirty = true;
  ReconnectLoop::start_lost()
}

/// [`run_interactive_with`] on a daemon that is up. A plain function: the
/// caller awaits the very future of [`run_interactive_with`], with no
/// wrapper state around it.
///
/// # Errors
///
/// See [`run_interactive_with`].
pub fn run_interactive(
  options: InteractiveOptions,
  ui: UiMode,
) -> impl Future<Output = Result<InteractiveOutcome>> + Send {
  run_interactive_with(options, ui, DaemonLink::Up)
}

/// Run the interactive UI on the daemon `link` names until the user exits
/// (terminal) or the plan completes (headless).
///
/// Every error return funnels through the one exit restore: an early `?`
/// between the surface mount and the deliberate tail teardown (a draw
/// failure, a key-handler transport error, a suspend/resume failure)
/// must not hand the shell a terminal still in TUI state -- raw mode,
/// the live area, the enhancement modes armed. The restore is
/// idempotent, so a return after the tail already ran (the startup
/// refusal path finishes the surface itself) only re-emits the two
/// unconditional tail bytes.
///
/// # Errors
///
/// Returns `Err` when the interactive surface fails (the daemon start or
/// connection, a transport error in a key handler, a draw failure, a
/// suspend/resume failure); the restore runs first whenever this run
/// owned or adopted the terminal.
pub async fn run_interactive_with(
  options: InteractiveOptions,
  ui: UiMode,
  link: DaemonLink,
) -> Result<InteractiveOutcome> {
  let owns_terminal = matches!(ui, UiMode::Terminal);
  let surface_mounted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
  let mounted = std::sync::Arc::clone(&surface_mounted);
  surface_on_heap(options, ui, link, mounted)
    .await
    .inspect_err(|_| {
      if owns_terminal
        && (surface_mounted.load(std::sync::atomic::Ordering::SeqCst)
          || crossterm::terminal::is_raw_mode_enabled().unwrap_or(false))
      {
        crate::exit_restore::restore_terminal();
      }
    })
}

/// The surface's future, boxed. Its state (the whole session loop with
/// every key handler's future nested in it) is tens of KiB, and the
/// runtime polls the caller's future on the thread's own stack: by value,
/// each frame that moves it holds a copy, enough to overflow a 2 MiB
/// thread on a debug build. A plain function, so the one unboxed copy
/// lives in a frame that returns before the first poll.
fn surface_on_heap(
  options: InteractiveOptions,
  ui: UiMode,
  link: DaemonLink,
  surface_mounted: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Pin<Box<impl Future<Output = Result<InteractiveOutcome>> + Send>> {
  Box::pin(run_interactive_surface(options, ui, link, surface_mounted))
}

/// A key's daemon work failed: a daemon refusal answered its request (the
/// connection stays healthy), or the connection could not carry it at all
/// (a timeout on a sent request, a down or reconnecting daemon). The TS
/// `showError` row surfaces it and the loop keeps running with the editor
/// state preserved -- a failed request never exits the client while the
/// reconnect driver owns the recovery (the operator's kicked-out class).
/// Everything else (protocol corruption) stays fatal.
fn surface_request_error(
  session: &mut SessionUi,
  view: &mut AgentView,
  outcome: Result<()>,
) -> Result<()> {
  outcome.or_else(|error| {
    if request_refused_or_unreachable(&error) {
      session.error_row(&format!("{error:#}"), view);
      Ok(())
    } else {
      Err(error)
    }
  })
}

/// The startup open's daemon connection: the client and its event stream.
type StartupConnection = Pin<
  Box<
    dyn Future<Output = Result<(DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>)>> + Send,
  >,
>;

/// The UI's daemon connection (connect, hello, bounded retries).
async fn connect_ui(
  socket_path: &Path,
) -> Result<(DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
  DaemonClient::connect_with_retry(socket_path)
    .await
    .context("the interactive UI could not attach to the daemon")
}

async fn run_interactive_surface(
  options: InteractiveOptions,
  ui: UiMode,
  link: DaemonLink,
  surface_mounted: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<InteractiveOutcome> {
  // The TS theme emits raw ANSI color codes regardless of NO_COLOR; match
  // that so the same terminal renders the same frames either way.
  crossterm::style::force_color_output(true);
  let (connection, mut start_lines): (StartupConnection, _) = match link {
    DaemonLink::Up => (
      Box::pin(std::future::ready(Ok(
        connect_ui(&options.socket_path).await?,
      ))),
      None,
    ),
    DaemonLink::Starting { started, lines } => {
      let socket_path = options.socket_path.clone();
      (
        Box::pin(async move {
          started.await?;
          connect_ui(&socket_path).await
        }),
        Some(lines),
      )
    }
  };
  let mut told_lines: Vec<String> = Vec::new();
  let (notes_tx, mut notes_rx) = mpsc::unbounded_channel::<crate::session_ui::InterruptNote>();
  // The backgrounded compaction abort reports here; the loop folds a
  // failed abort into the transcript note and clears the stuck loader.
  let (compaction_abort_tx, mut compaction_abort_rx) =
    mpsc::unbounded_channel::<crate::session_ui::CompactionAbortNote>();
  let (prompt_tx, mut prompt_rx) = mpsc::unbounded_channel::<crate::session_ui::PromptSubmitNote>();
  let mut deferred_prompt_notes = Vec::new();
  // The `/reload` task reports here; the loop folds the client-side
  // re-reads (keybindings, theme) and the outcome row.
  let (reload_tx, mut reload_rx) = mpsc::unbounded_channel::<crate::session_ui::ReloadNote>();
  // The background model-catalog refresh (`get_model_catalog`) reports
  // here; the loop folds it into the picker catalog and any open picker.
  let (catalog_tx, mut catalog_rx) = mpsc::unbounded_channel::<crate::session_ui::CatalogLanding>();
  let (heartbeats_tx, mut heartbeats_rx) =
    mpsc::unbounded_channel::<crate::session_ui::HeartbeatsUpdate>();
  let (auth_panel_tx, mut auth_panel_rx) =
    mpsc::unbounded_channel::<crate::auth_panel::AuthPanelRequest>();
  let (bash_tx, mut bash_rx) = mpsc::unbounded_channel::<crate::session_ui::BashActivityUpdate>();
  let (factory_tx, mut factory_rx) = mpsc::unbounded_channel::<crate::session_ui::FactoryUpdate>();
  let (workflow_tx, mut workflow_rx) = mpsc::unbounded_channel();
  let (commands_tx, mut commands_rx) =
    mpsc::unbounded_channel::<crate::session_ui::CommandCatalogUpdate>();
  // The open-time chat-view fetch (`get_chat_view`) reports here; the
  // loop folds the view into the transcript as its startup block.
  let (chat_view_tx, mut chat_view_rx) =
    mpsc::unbounded_channel::<crate::session_ui::ChatViewUpdate>();
  // The `/memory` tree's level fetches (`get_memory_tree`) report here;
  // the loop folds each level into the open tree.
  let (memory_tree_tx, mut memory_tree_rx) =
    mpsc::unbounded_channel::<crate::session_ui::MemoryTreeUpdate>();
  let (agent_messages_tx, mut agent_messages_rx) =
    mpsc::unbounded_channel::<crate::session_ui::AgentsUpdate>();
  // A dictation take reports its steps here (recording, transcribing,
  // the transcript or the failure).
  let (dictation_tx, mut dictation_rx) =
    mpsc::unbounded_channel::<crate::dictation::DictationUpdate>();
  let exit_guard = ExitGuard::new();

  let resolved_theme =
    crate::theme_catalog::load_client_theme(options.client_settings.as_deref(), &options.theme);
  let mut view = AgentView::new(resolved_theme.theme);
  view.editor.enable_predictions();
  view.code_block_indent = options.code_block_indent.clone();
  view.editor.set_autocomplete_provider(
    crate::autocomplete::CombinedAutocompleteProvider::from_registry(options.cwd.clone()),
  );
  view.editor.set_keybindings(options.keybindings.clone());
  // The `terminal.showImages` setting rides the startup options (TS
  // `getShowImages`), resolved by the composition root.
  view.show_images = options.show_images;
  view.layout = options.layout;
  view.screen_mode = match options.layout {
    crate::studio::Layout::Terminal => options.screen_mode,
    crate::studio::Layout::Studio => crate::screen_mode::ScreenMode::Fullscreen,
  };
  if let Some(settings) = &options.client_settings {
    view.show_hardware_cursor = settings.show_hardware_cursor();
    view.pace_rate = settings.stream_pace();
    view.show_speed = settings.show_speed();
    view.pinned_agents = settings.pinned_agents();
    view.stuck_after_secs = settings.stuck_after_secs();
    view.chrome.limits_on = settings.budget_limits_on();
    // Every frame the off-screen check rejects goes to the agent log.
    let log = std::sync::Arc::clone(settings);
    crate::inline_term::log_rejections_with(Box::new(move |message| {
      log.log_render_error(message);
    }));
    view.quiet_startup = settings.quiet_startup();
    view.detail = crate::chat::Detail::from_wire_name(&settings.chat_detail());
  }
  apply_startup_chrome(&mut view, &options);
  // The status line's git segments: probed off the render path, every
  // change folded in by the loop below.
  let mut git_rx = crate::git_placement::watch(options.cwd.clone());
  let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiInput>();
  let _surface_restore = crate::exit_restore::SurfaceRestore::armed();
  let mut renderer = Renderer::setup(ui, ui_tx, exit_guard.clone(), &surface_mounted)?;
  // Headless verification runs capture the OSC 52 clipboard channel
  // instead of writing it to the plain pipes.
  let headless = !renderer.is_terminal();
  let frame_gated = renderer.frame_gated();
  let new_session = matches!(
    &options.session,
    SessionSelection::New | SessionSelection::NewChild { .. }
  );
  let opening_paints = !headless && new_session;
  if opening_paints {
    renderer.draw(&mut view)?;
  }
  let mut open_task = {
    let options = options.clone();
    let notes_tx = notes_tx.clone();
    let compaction_abort_tx = compaction_abort_tx.clone();
    let prompt_tx = prompt_tx.clone();
    let reload_tx = reload_tx.clone();
    let catalog_tx = catalog_tx.clone();
    let auth_panel_tx = auth_panel_tx.clone();
    let heartbeats_tx = heartbeats_tx.clone();
    let bash_tx = bash_tx.clone();
    let factory_tx = factory_tx.clone();
    let workflow_tx = workflow_tx.clone();
    let commands_tx = commands_tx.clone();
    let chat_view_tx = chat_view_tx.clone();
    let memory_tree_tx = memory_tree_tx.clone();
    let agent_messages_tx = agent_messages_tx.clone();
    let dictation_tx = dictation_tx.clone();
    tokio::spawn(async move {
      let (client, events) = connection.await.map_err(OpenFailure::Connect)?;
      let session = SessionUi::open(
        client,
        &options,
        notes_tx,
        compaction_abort_tx,
        prompt_tx,
        reload_tx,
        catalog_tx,
        auth_panel_tx,
        crate::session_ui::ActivityUpdates {
          heartbeats: heartbeats_tx,
          bash: bash_tx,
          factory: factory_tx,
          workflows: workflow_tx,
          commands: commands_tx,
          chat_view: chat_view_tx,
          memory_tree: memory_tree_tx,
          agent_messages: agent_messages_tx,
          dictation: dictation_tx,
        },
      )
      .await
      .map_err(OpenFailure::Open)?;
      Ok::<_, OpenFailure>((events, session))
    })
  };
  let mut pending: VecDeque<UiInput> = VecDeque::new();
  let mut ui_input_closed = false;
  let mut opening_clock = FrameClock::default();
  let mut opening_dirty = false;
  let open_outcome = loop {
    // Echo frames measure from the input; forced draws (a startup
    // line or a fired deadline) measure from the end of the draw.
    let echo_at = tokio::select! {
        // The open completing is the phase's exit; the failure arms
        // below run against the same error exactly as before.
        open_result = &mut open_task => {
            break open_result.unwrap_or_else(|join_error| Err(OpenFailure::Open(
                anyhow::anyhow!("the session open task failed: {join_error}"),
            )));
        }
        start_line = when_armed(start_lines.as_mut().map(mpsc::UnboundedReceiver::recv)) => {
            let Some(told) = start_line else {
                // The start ended: nothing more comes.
                start_lines = None;
                continue;
            };
            view.push_entry(crate::chat::ChatEntry::Status {
                text: told.clone(),
                kind: crate::chat::StatusKind::Info,
            });
            told_lines.push(told);
            if headless {
                continue;
            }
            None
        }
        maybe_input = ui_rx.recv(), if !ui_input_closed => {
            let echoing = new_session && pending.is_empty();
            match maybe_input {
                None => {
                    ui_input_closed = true;
                }
                Some(UiInput::Key(key)) => {
                        if let Some(id) = crate::keys::key_event_to_id(&key) {
                            if echoing
                                && view.editor.keybindings().matches(&id, "app.exit")
                                && view.editor.get_text().is_empty()
                            {
                                exit_guard.arm_for_exit();
                                renderer.finish(SurfaceExit::Process, &view);
                                return Ok(InteractiveOutcome::default());
                            }
                            let editor_motion = matches!(
                                id.as_str(),
                                "backspace" | "delete" | "left" | "right" | "space"
                            ) || id.chars().count() == 1;
                            if echoing
                                && editor_motion
                                && !crate::session_ui::opening_echo_key_claimed(
                                    view.editor.keybindings(),
                                    &id,
                                    &view.editor,
                                )
                            {
                                view.editor.handle_input(&id);
                                opening_dirty = true;
                            } else {
                                pending.push_back(UiInput::Key(key));
                            }
                        }
                    }
                Some(UiInput::Paste(text)) if echoing => {
                    let _ = view.editor.handle_paste(&text);
                    opening_dirty = true;
                }
                // Order-insensitive like a resize: the window moves
                // now and the echo path stays open.
                Some(UiInput::Scroll(request)) => {
                    scroll_view(&mut view, request);
                    opening_dirty = true;
                }
                Some(UiInput::Resize) => {
                    resize_view(&mut view);
                    opening_dirty = true;
                }
                Some(other) => pending.push_back(other),
            }
            if !opening_paints || !opening_dirty {
                continue;
            }
            let now = Instant::now();
            if !opening_clock.ready(now) {
                continue;
            }
            Some(now)
        }
        // The coalesced echo frame's deadline (armed only while a
        // dirty frame waits out the render interval).
        () = wake_at(opening_clock.deadline) => None,
    };
    renderer.draw(&mut view)?;
    opening_clock.painted(echo_at.unwrap_or_else(Instant::now));
    opening_dirty = false;
  };
  let (mut events, mut session) = match open_outcome {
    Ok(opened) => opened,
    Err(OpenFailure::Open(error)) => {
      return finish_failed_open(error, &options.session, &exit_guard, renderer, &view);
    }
    Err(OpenFailure::Connect(error)) => {
      return finish_failed_connect(error, &exit_guard, renderer, &mut view, &mut ui_rx).await;
    }
  };
  session.exit_guard = exit_guard.clone();
  let mut reader_dead = session.client.reader_dead();
  let mut status = if headless {
    session.osc_sink = crate::clipboard::OscSink::Buffer(Vec::new());
    super::status::StatusLink::new(crate::clipboard::OscSink::Buffer(Vec::new()))
  } else {
    super::status::StatusLink::new(crate::clipboard::OscSink::Stdout)
  };
  session.spawn_model_catalog_refresh();
  session.rebuild_view(&mut view, &crate::session_ui::RebuildKind::Rebind);
  // The daemon start's lines (an older daemon waited for and replaced),
  // the ones the open outran included.
  if let Some(lines) = start_lines.as_mut() {
    while let Ok(line) = lines.try_recv() {
      told_lines.push(line);
    }
  }
  for line in told_lines {
    view.push_entry(crate::chat::ChatEntry::Status {
      text: line,
      kind: crate::chat::StatusKind::Info,
    });
    session.dirty = true;
  }
  let daemon_notice = eukhe_client::daemon_build::kept_daemon_notice(
    eukhe_client::daemon_build::Build::THIS,
    session.client.daemon_build(),
  );
  push_warning_notice(&mut session, &mut view, daemon_notice);
  session.warning_rows(&resolved_theme.warnings, &mut view);
  let binds_warnings = view.editor.keybindings().warnings().to_vec();
  session.warning_rows(&binds_warnings, &mut view);
  let tmux_notice = check_tmux_keyboard_setup().await;
  push_warning_notice(&mut session, &mut view, tmux_notice);
  if let Some(provider) = session.current_model_provider().await {
    session
      .maybe_warn_anthropic_subscription_auth_if_subscribed(Some(provider.as_str()), &mut view)
      .await;
  }
  session.restore_prompt_stash_on_open(&mut view);
  let mut staged_update = options.restart.as_ref().map(|restarter| restarter.staged());
  let mut follow_up = super::prediction::FollowUp::default();
  session.show_update_notice(&mut view);
  // Whether the headless plan completed (the plan's final
  // `HeadlessDone`; the run loop's idle gate ends the run on it).
  let mut headless_done = false;
  let mut headless_settle_deadline: Option<Instant> = None;
  if let Some(initial) = &options.initial_message {
    session
      .submit_prompt(initial, crate::session_ui::SubmitBehavior::Steer, &mut view)
      .await?;
  }

  if !pending.is_empty() && session.dirty {
    renderer.paint(&mut session, &mut view)?;
  }
  status.sync(&session, &view)?;

  // `pending` rides in from the opening phase: typed-ahead inputs
  // queued behind the open dispatch first, in order.
  let mut last_bash_refresh = Instant::now();
  let mut last_factory_refresh = Instant::now();
  let mut clock = FrameClock::default();
  let mut quiet_tick_deadline: Option<Instant> = None;
  let mut anim_started: Option<Instant> = None;
  let mut last_pulse_phase: usize = usize::MAX;
  let mut hint_painted = false;
  let mut running = true;
  // Only the queue head can arm a barrier. Its deadline and captured
  // frame count are set once and released together.
  let mut barrier: Option<(Instant, usize)> = None;
  let mut reconnect: Option<ReconnectLoop> = None;
  let mut reconnect_connect: Option<ReconnectConnect> = None;
  // The reader-death watch is one-shot: once the loss is handled, the
  // arm parks so the closed watch cannot hot-spin the select loop.
  let mut reader_loss_handled = false;
  let mut supervisor_lost = false;
  // Set once the event channel has returned None (a closed connection's
  // recv() resolves None instantly and forever -- see the events arm).
  let mut events_closed = false;
  let mut session_reconnect: Option<SessionReconnect> = None;

  'run: while running {
    follow_up.observe(&session, &mut view, &options);
    while let Some(input) = pending.pop_front() {
      session.dirty |= !matches!(
        input,
        UiInput::Wait { .. } | UiInput::SubmitAndSettle { .. }
      );
      if matches!(
        input,
        UiInput::Key(_) | UiInput::Paste(_) | UiInput::Submit(_)
      ) {
        status.user_acted(&session);
        follow_up.cancel();
      }
      match input {
        UiInput::SubmitAndSettle { text, timeout_ms } => {
          match settled_sequence(
            &session.client,
            session.active_session_id.clone(),
            text,
            timeout_ms,
          )
          .await
          {
            Ok(settled) => {
              barrier = Some((Instant::now() + Duration::from_millis(timeout_ms), 0));
              pending.push_front(UiInput::Wait {
                condition: WaitFor::Sequence(settled),
                timeout_ms,
              });
            }
            Err(error) => {
              session.note(&format!("settle barrier failed: {error:#}"), &mut view);
            }
          }
          continue;
        }
        UiInput::Wait {
          condition,
          timeout_ms,
        } => {
          let frames = renderer.headless_frames().unwrap_or_default();
          if !condition.holds(&session, &view, frames, barrier.map(|(_, count)| count)) {
            barrier = None;
            continue;
          }
          if barrier.is_some_and(|(deadline, _)| Instant::now() > deadline) {
            barrier = None;
            session.note(condition.timeout_note(), &mut view);
            // Idle timeout yields one frame; render and sequence
            // timeouts let the next input proceed in this batch.
            if matches!(condition, WaitFor::Idle) {
              break;
            }
            continue;
          }
          barrier.get_or_insert_with(|| {
            (
              Instant::now() + Duration::from_millis(timeout_ms),
              frames.len(),
            )
          });
          pending.push_front(UiInput::Wait {
            condition,
            timeout_ms,
          });
          break;
        }
        UiInput::Key(key) => match view.selection_key(&key) {
          SelectionKey::Spent => {}
          SelectionKey::Copy(text) => session.copy_selection(&text, &mut view),
          SelectionKey::Pass => {
            let handled = session.handle_key(key, &mut view, &mut running).await;
            surface_request_error(&mut session, &mut view, handled)?;
            hand_terminal_to_requests(&mut session, &mut view, &mut renderer).await;
            if session.pending_mcp_auth() {
              session.run_mcp_auth(&mut view);
            }
          }
        },
        UiInput::Paste(text) => {
          if view.auth_panel.is_some() {
            session.paste_to_auth_panel(&text, &mut view);
          } else {
            session.handle_paste(&text, &mut view);
          }
        }
        UiInput::SettleIdle => {
          session.materialize_editor_autocomplete(&mut view);
        }
        UiInput::Submit(text) => {
          let dispatched = session
            .submit_prompt(&text, crate::session_ui::SubmitBehavior::Steer, &mut view)
            .await;
          if let Err(error) = dispatched {
            session.error_row(&format!("{error:#}"), &mut view);
            view.editor.set_text(&text);
            session.dirty = true;
          }
        }
        UiInput::HeadlessDone => headless_done = true,
        UiInput::Scroll(request) => scroll_view(&mut view, request),
        UiInput::Mouse(mouse) => {
          if let Some(text) = view.selection_mouse(mouse.kind, mouse.column, mouse.row) {
            session.copy_selection(&text, &mut view);
          }
        }
        UiInput::Resize => {
          resize_view(&mut view);
        }
      }
      let new_session = session.take_new_session_request();
      if !headless && (pending.is_empty() || new_session.is_some()) {
        if !handing_off(&session) {
          view.chrome.tray_override = session.tray_override(&view);
          renderer.draw(&mut view)?;
          clock.painted(Instant::now());
          last_pulse_phase = view.pulse_frame;
        }
        session.dirty = false;
      }
      if let Some(request) = new_session {
        if headless {
          // The headless capture records the same frame.
          view.chrome.tray_override = session.tray_override(&view);
          renderer.paint(&mut session, &mut view)?;
        }
        let started = session.start_new_session(request, &mut view).await;
        surface_request_error(&mut session, &mut view, started)?;
      }
      // An exit key must not wait out the select tick before the
      // bounded shutdown path runs.
      if !running {
        break;
      }
      if !headless && session.exit_requested && handing_off(&session) {
        break 'run;
      }
      if headless || session.exit_requested {
        break;
      }
    }
    status.sync(&session, &view)?;
    if headless_done {
      let idle_barrier = matches!(
        pending.front(),
        Some(UiInput::Wait {
          condition: WaitFor::Idle,
          ..
        })
      );
      let settle = HeadlessSettle::snapshot(&session, &view, pending.len(), idle_barrier);
      if settle.settled() {
        break;
      }
      let deadline = headless_settle_deadline
        .get_or_insert_with(|| Instant::now() + Duration::from_millis(HEADLESS_SETTLE_TIMEOUT_MS));
      if Instant::now() >= *deadline {
        anyhow::bail!(
          "the headless run's settle did not complete within {}ms of the plan's completion: {}",
          HEADLESS_SETTLE_TIMEOUT_MS,
          settle.blockers().join("; ")
        );
      }
    }

    if (!running || session.exit_requested)
      && clock
        .deadline
        .is_none_or(|deadline| deadline > Instant::now())
    {
      clock.deadline = Some(Instant::now());
    }
    session.dirty |= view.drain_tty();
    session.dirty |= crate::app::show_rejection(&mut view) || view.is_pacing();
    if session.dirty && clock.deadline.is_none() {
      clock.deadline = Some(Instant::now());
    }
    clock.deadline = [
      clock.deadline,
      barrier.map(|(deadline, _)| deadline),
      session.ctrl_c_hint_expiry(),
      view.toasts.next_expiry(),
      anim_started.map(|started| next_spinner_deadline(started, Instant::now())),
    ]
    .into_iter()
    .flatten()
    .min();
    let was_active = session.turn_active;
    let autocomplete_pending = view.editor.has_pending_autocomplete();
    let bash_refresh_wanted = session.kernel_bash_supported();
    let factory_refresh_wanted =
      session.factory_activity_supported() || session.workflow_activity_supported();
    quiet_tick_deadline = if autocomplete_pending || headless_done {
      quiet_tick_deadline.or_else(|| Some(Instant::now() + QUIET_TICK_INTERVAL))
    } else {
      None
    };
    let tty_wake = view.tty_pane.as_ref().map(crate::tty_pane::TtyPane::wake);
    tokio::select! {
        maybe_event = events.recv(), if !events_closed || reconnect.is_none() => {
            if let Some(event) = maybe_event {
                apply_event_batch(event, &mut events, &mut session, &mut view);
                if session.transcript_stale {
                    session.rebuild_transcript(&mut view).await;
                    session.refresh_stats().await;
                    session.rebuild_tray(&mut view);
                }
                // A settled turn refreshes the tray's context usage.
                if was_active && !session.turn_active {
                    session.refresh_stats().await;
                    session.rebuild_tray(&mut view);
                }
                if let Some(current) = session.pending_rebind.take() {
                    match session
                        .attach_session(&current, crate::session_ui::DockFold::FirstFrame)
                        .await
                    {
                        Ok(()) => session.rebuild_view(
                            &mut view,
                            &crate::session_ui::RebuildKind::Rebind,
                        ),
                        Err(error) => session.note(
                            &format!("session rebind failed: {error:#}"),
                            &mut view,
                        ),
                    }
                }
                arm_shutdown_recovery(
                    &mut session,
                    &mut view,
                    &mut reconnect,
                    &mut session_reconnect,
                );
                if let Some(lost) = session.transport_lost.take_if(|_| session_reconnect.is_none()) {
                    if reconnect.is_none() {
                        if supervisor_lost {
                            reconnect = Some(lost_connection(&mut session, &mut view));
                            supervisor_lost = false;
                        } else {
                            session.note_as(
                                "Daemon connection lost; reconnecting...",
                                crate::chat::StatusKind::Warning,
                                &mut view,
                            );
                            session_reconnect = Some(SessionReconnect::start(&lost));
                        }
                    }
                    session.dirty = true;
                }
            } else {
                events_closed = true;
                arm_shutdown_recovery(
                    &mut session,
                    &mut view,
                    &mut reconnect,
                    &mut session_reconnect,
                );
                reconnect.get_or_insert_with(|| lost_connection(&mut session, &mut view));
            }
            apply_deferred_prompts(&mut deferred_prompt_notes, &mut session, &mut view).await?;
        }
        reader_death = reader_dead.changed(), if !reader_loss_handled => {
            reader_loss_handled = true;
            if reader_death.is_ok() && *reader_dead.borrow_and_update() {
                drain_events(&mut events, &mut session, &mut view);
                if !arm_shutdown_recovery(
                    &mut session,
                    &mut view,
                    &mut reconnect,
                    &mut session_reconnect,
                ) {
                    let direct = session.client.direct_session_id().is_some();
                    if direct {
                        supervisor_lost = true;
                    } else {
                        session.dirty |= session_reconnect.take().is_some();
                    }
                    session.dirty |= direct;
                    reconnect.get_or_insert_with(|| lost_connection(&mut session, &mut view));
                }
                apply_deferred_prompts(&mut deferred_prompt_notes, &mut session, &mut view).await?;
            }
        }
        maybe_input = ui_rx.recv(), if !headless_done => {
            if let Some(input) = maybe_input {
                if matches!(input, UiInput::Key(_) | UiInput::Paste(_)) {
                    quiet_tick_deadline = None;
                }
                pending.push_back(input);
                if !headless {
                    while let Ok(more) = ui_rx.try_recv() {
                        pending.push_back(more);
                    }
                }
            }
        }
        Some(note) = notes_rx.recv() => session.apply_background_note(note, &mut view),
        Some(outcome) = compaction_abort_rx.recv() => {
            session.apply_compaction_abort_outcome(outcome, &mut view);
        }
        Some(outcome) = reload_rx.recv() => session.apply_reload_outcome(outcome, &mut view).await,
        Some(update) = catalog_rx.recv() => session.apply_catalog_landing(update, &mut view),
        Some(request) = auth_panel_rx.recv() => {
            session.apply_auth_panel_request(request, &mut view).await;
        }
        Some(update) = heartbeats_rx.recv() => session.apply_heartbeat_update(update, &mut view),
        Some(update) = bash_rx.recv() => session.apply_bash_activity(update, &mut view),
        Some(update) = workflow_rx.recv() => session.apply_workflow_update(update, &mut view),
        Some(update) = factory_rx.recv() => session.apply_factory_update(update, &mut view),
        Some(update) = commands_rx.recv() => session.apply_command_catalog(update, &mut view),
        Some(update) = chat_view_rx.recv() => session.apply_chat_view(update, &mut view),
        Some(update) = memory_tree_rx.recv() => session.apply_memory_tree_update(update, &mut view),
        Some(outcome) = agent_messages_rx.recv() => session.apply_agents_update(outcome, &mut view),
        suggestion = follow_up.receive() => {
            if let Some(text) = suggestion {
                view.editor.set_prediction(Some(text));
                session.dirty = true;
            }
        }
        Some(update) = dictation_rx.recv() => session.apply_dictation_update(update, &mut view),
        Some(placement) = git_rx.recv() => {
            if view.chrome.git != placement {
                view.chrome.git = placement;
                session.dirty = true;
            }
        }
        staged = when_armed(staged_update.as_mut().map(tokio::sync::watch::Receiver::changed)) => {
            if staged.is_ok() {
                session.show_update_notice(&mut view);
            } else {
                // The seam dropped its sender: nothing more is staged.
                staged_update = None;
            }
        }
        Some(note) = prompt_rx.recv() => {
                if events.is_empty() {
                    session.apply_prompt_outcome(note, &mut view).await?;
                } else {
                    deferred_prompt_notes.push(note);
                }
        }
        () = wake_at(reconnect.as_ref().map(|state| state.next_attempt)), if reconnect_connect.is_none() => {
            let Some(state) = &reconnect else { continue };
            let (deadline, kind, failed_connects) = (state.deadline, state.kind, state.failed_connects);
            if tokio::time::Instant::now() > deadline {
                close_expired_recovery(&mut session, &mut view, kind);
                reconnect = None;
                session.dirty = true;
                running = false;
                continue;
            }
            let socket_path = options.socket_path.clone();
            let (attempt_tx, attempt_rx) = tokio::sync::oneshot::channel();
            reconnect_connect = Some(attempt_rx);
            let relaunch = match super::reconnect::connect_leg(kind, failed_connects) {
                super::reconnect::ConnectLeg::Connect => None,
                super::reconnect::ConnectLeg::RelaunchThenConnect => {
                    options.daemon_launcher.clone()
                }
            };
            if relaunch.is_some() && failed_connects == 1 {
                session.note_as(
                    "the Eukhe daemon is not answering; starting it again...",
                    crate::chat::StatusKind::Warning,
                    &mut view,
                );
                session.dirty = true;
            }
            tokio::spawn(async move {
                let _ = attempt_tx
                    .send(super::reconnect::connect_attempt(relaunch, &socket_path).await);
            });
        }
        maybe_attempt = when_armed(reconnect_connect.as_mut()) => {
            reconnect_connect = None;
            let Some(state) = reconnect.take() else { continue };
            if tokio::time::Instant::now() > state.deadline {
                close_expired_recovery(&mut session, &mut view, state.kind);
                session.dirty = true;
                running = false;
                continue;
            }
            match maybe_attempt {
                Ok(Ok((client, fresh_events))) => {
                    match session.reattach_after_recovery(client, &mut view).await {
                        Ok(crate::session_ui::ReattachOutcome::Attached) => {
                            events = fresh_events;
                            events_closed = false;
                            reader_dead = session.client.reader_dead();
                            supervisor_lost = false;
                            session_reconnect = None;
                            reader_loss_handled = false;
                        }
                        Ok(crate::session_ui::ReattachOutcome::AttachBudgetExceeded) => {
                            session.note(
                                "the daemon is still restoring -- retrying...",
                                &mut view,
                            );
                            reconnect = Some(state.next_attempt());
                        }
                        Err(error) => {
                                session.note_as(
                                    &format!("reattach failed: {error:#} -- retrying..."),
                                    crate::chat::StatusKind::Warning,
                                    &mut view,
                                );
                            reconnect = Some(state.next_attempt());
                        }
                    }
                    session.dirty = true;
                }
                Ok(Err(error)) => {
                    match state.fail_connect(&error) {
                        super::reconnect::FailureAction::Stop { notice } => {
                            session.note_as(
                                &notice,
                                crate::chat::StatusKind::Warning,
                                &mut view,
                            );
                            reconnect = None;
                            session.dirty = true;
                            running = false;
                        }
                        super::reconnect::FailureAction::Retry { mut state, notice } => {
                            if state.last_error.as_deref() != Some(notice.as_str()) {
                                session.note_as(
                                    &notice,
                                    crate::chat::StatusKind::Warning,
                                    &mut view,
                                );
                                state.last_error = Some(notice);
                            }
                            reconnect = Some(state);
                        }
                    }
                }
                Err(_) => {
                    // The attempt leg was dropped (a superseded
                    // attempt): the next tick re-arms.
                    reconnect = Some(state);
                }
            }
        }
        () = wake_at(session_reconnect.as_ref().map(|state| state.next_attempt)) => {
            if let Some(state) = session_reconnect.take() {
                session_reconnect = retry_session_attach(&mut session, &mut view, state).await;
            }
        }
        () = wake_at(quiet_tick_deadline) => {
            quiet_tick_deadline = None;
            let input = ui_rx.try_recv().ok();
            let typing = matches!(input, Some(UiInput::Key(_) | UiInput::Paste(_)));
            pending.extend(input);
            if !typing {
                session.materialize_editor_autocomplete(&mut view);
            }
        }
        () = wake_at(bash_refresh_wanted.then(|| last_bash_refresh + ACTIVITY_POLL_INTERVAL)) => {
            last_bash_refresh = Instant::now();
            session.spawn_bash_activity_refresh();
        }
        () = wake_at(factory_refresh_wanted.then(|| last_factory_refresh + ACTIVITY_POLL_INTERVAL)) => {
            last_factory_refresh = Instant::now();
            session.spawn_factory_refresh();
            session.spawn_workflow_refresh();
        }
        // The drain below the select folds the wake's output into `dirty`.
        () = when_armed(tty_wake.as_ref().map(|wake| wake.notified())) => {}
        () = wake_at(clock.deadline) => {
            // The coalesced frame's deadline arrived: the render gate
            // below paints the accumulated state now.
        }
    }

    session.dirty |= view.drain_tty();

    // The dock follows the clock: the loop's duration limit counts
    // down on every refresh; the row only repaints when it changes.
    session.sync_activity_dock_focus(&mut view);

    let animating = session.turn_active
      || view.working.is_some()
      || view.retry.is_some()
      || view.compaction.is_some()
      || view.agents_panel_shown()
      || view
        .worker_pane
        .as_ref()
        .is_some_and(crate::worker_pane::WorkerPane::working);
    if animating {
      let now = Instant::now();
      let started = *anim_started.get_or_insert(now);
      let phase = (now.duration_since(started).as_millis() / SPINNER_INTERVAL_MS) as usize;
      view.pulse_frame = phase;
      session.dirty |= phase != last_pulse_phase;
      let next_phase = next_spinner_deadline(started, now);
      if clock.deadline.is_none_or(|deadline| deadline > next_phase) {
        clock.deadline = Some(next_phase);
      }
    } else {
      anim_started = None;
      last_pulse_phase = usize::MAX;
    }

    let hint_visible = session.ctrl_c_hint_expiry().is_some();
    session.dirty |= hint_painted && !hint_visible;
    hint_painted = hint_visible;

    session.dirty |= view.toasts.prune_expired(Instant::now());

    view.chrome.tray_override = session.tray_override(&view);
    status.sync(&session, &view)?;

    if session.dirty {
      if !frame_gated || clock.ready(Instant::now()) {
        renderer.paint(&mut session, &mut view)?;
        clock.painted(Instant::now());
        last_pulse_phase = view.pulse_frame;
      }
    } else if clock
      .deadline
      .is_some_and(|deadline| deadline <= Instant::now())
    {
      clock.deadline = None;
    }
    running &= !session.exit_requested;
  }

  let handoff = handing_off(&session);
  let (surface_exit, leave) = if handoff {
    (SurfaceExit::Handoff, crate::terminal_status::Leave::Handoff)
  } else {
    let last_run = session.last_run_end();
    (
      SurfaceExit::Process,
      crate::terminal_status::Leave::Process { last_run },
    )
  };
  let status_reports = status.leave(leave)?;
  if !headless && !handoff {
    exit_guard.arm_for_exit();
  }
  if handoff {
    session.stash_draft_for_agents_view(&view);
  }
  session.release_prompt_stash_session();
  let plain_exit = !handoff && session.restart_target.is_none();
  let resume_hint = if plain_exit {
    session.exit_resume_hint(&view.theme).await
  } else {
    None
  };
  if session.open_agents_view {
    session.detach_for_handoff();
  } else {
    session.detach_for_exit().await;
  }
  let outcome = InteractiveOutcome {
    active_session_id: session.active_session_id.clone(),
    session_id: session.session_id.clone(),
    resume_hint,
    last_assistant_text: session.last_assistant_text.clone(),
    frames: renderer.finish(surface_exit, &view),
    // The headless OSC 52 capture (terminal runs wrote the sequences
    // to stdout as they happened).
    clipboard_emissions: session.take_osc_emissions(),
    status_reports,
    return_to_agents_view: session.open_agents_view,
    agents_view_scope: session.scoped_agents_view.take(),
    selection_request: session.pending_selection,
    agents_view_notice: None,
    restart: session.restart_target.take(),
  };
  // The agents-view handoff's background detach owns this connection now
  // (it closes once the daemon answers); every other exit closes it here.
  if !session.open_agents_view {
    session.client.close();
  }
  if !plain_exit {
    exit_guard.cancel();
  }
  Ok(outcome)
}
