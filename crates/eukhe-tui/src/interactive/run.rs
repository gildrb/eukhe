//! The run concern (moved with its concern): the interactive run's entry
//! point, the terminal/headless surface loop with the reconnect and
//! settle gates, and the loop's timing constants. The open's failure
//! routes, the terminal handoffs, the spinner cadence, and the reconnect
//! attempts live in their own modules.

use super::headless::{settled_sequence, wait_idle_holds};
use super::open_failure::{finish_failed_connect, finish_failed_open, OpenFailure};
use super::reconnect::{close_expired_recovery, retry_session_attach};
use super::render::{hand_terminal_to_requests, next_spinner_deadline, SPINNER_INTERVAL_MS};
use super::{
    apply_startup_chrome, arm_shutdown_recovery, check_tmux_keyboard_setup, mpsc, AgentView,
    DaemonClient, DaemonClientEvent, DaemonLink, Duration, ExitGuard, Future, HeadlessSettle,
    Instant, InteractiveOptions, InteractiveOutcome, Pin, ReconnectConnect, ReconnectLoop,
    RecoveryKind, Renderer, Result, SessionReconnect, SessionSelection, SessionUi, SurfaceExit,
    UiInput, UiMode, VecDeque,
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
    // The headless harness drives the same dispatch on plain pipes: it
    // never owned the terminal, so its error returns must not run a
    // restore (the mode gates it -- the distinction the headless e2e
    // binaries observe, not `restore_terminal`'s pipe no-op).
    let owns_terminal = matches!(ui, UiMode::Terminal);
    // A terminal-mode error that fired BEFORE this surface mounted (the
    // daemon connection refused at the top) must not tear down whatever
    // the CALLER had up: the restore runs only once this run's surface
    // actually mounted.
    let surface_mounted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mounted = std::sync::Arc::clone(&surface_mounted);
    match surface_on_heap(options, ui, link, mounted).await {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            // Restore when THIS run changed the terminal state (the flag
            // arms at the raw-mode entry inside `Renderer::setup`) OR
            // when it entered on a terminal already in raw mode (the
            // agents-view handoff: the adopting surface owns the release
            // even when it fails before mounting -- the process is
            // exiting and no other writer remains). A fresh-terminal
            // pre-mount failure (the daemon refused the connect) has
            // nothing to release and must not tear down the caller.
            if owns_terminal
                && (surface_mounted.load(std::sync::atomic::Ordering::SeqCst)
                    || crossterm::terminal::is_raw_mode_enabled().unwrap_or(false))
            {
                crate::exit_restore::restore_terminal();
            }
            Err(error)
        }
    }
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
    match outcome {
        Ok(()) => Ok(()),
        Err(error)
            if eukhe_client::daemon_client::is_daemon_rejection(&error)
                || eukhe_client::daemon_client::is_daemon_unreachable(&error) =>
        {
            session.error_row(&format!("{error:#}"), view);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// The startup open's daemon connection: the client and its event stream.
type StartupConnection = Pin<
    Box<
        dyn Future<Output = Result<(DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>)>>
            + Send,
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
    // The startup open's connection. A daemon that is up connects here,
    // before the surface mounts (a fresh-pane connect failure stays a
    // pre-mount failure, so the CLI open keeps its no-restore teardown); a
    // daemon still starting connects inside the open task, behind the
    // painted frame. A wait retry reconnects against the successor daemon.
    // The lines the daemon start tells while it replaces an older daemon:
    // each shows in the frame as it comes, and all of them again in the
    // opened session's transcript (the attach rebuilds the view).
    let (connection, mut start_lines): (StartupConnection, _) = match link {
        DaemonLink::Up => (
            Box::pin(std::future::ready(Ok(
                connect_ui(&options.socket_path).await?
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
    // Background notes (a failed abort request, the parked messages an
    // Escape withdrew) fold into the transcript and the editor through
    // the same loop that renders daemon events.
    let (notes_tx, mut notes_rx) = mpsc::unbounded_channel::<crate::session_ui::InterruptNote>();
    // The backgrounded compaction abort reports here; the loop folds a
    // failed abort into the transcript note and clears the stuck loader.
    let (compaction_abort_tx, mut compaction_abort_rx) =
        mpsc::unbounded_channel::<crate::session_ui::CompactionAbortNote>();
    // A backgrounded prompt round trip reports here (TS `onSubmit`
    // resolves `agentConnection.prompt` off the render path -- the
    // cleared editor paints before the daemon answers); the loop folds
    // the settled outcome into the session.
    let (prompt_tx, mut prompt_rx) =
        mpsc::unbounded_channel::<crate::session_ui::PromptSubmitNote>();
    // Prompt outcomes that arrived while daemon frames were still queued:
    // the daemon writes a command's frames before its answer, so those
    // frames apply first (the events arm folds these in after its batch).
    // A session command's answer is its completion, so its rows must
    // never trail it.
    let mut deferred_prompt_notes = Vec::new();
    // The `/reload` task reports here; the loop folds the client-side
    // re-reads (keybindings, theme) and the outcome row.
    let (reload_tx, mut reload_rx) = mpsc::unbounded_channel::<crate::session_ui::ReloadNote>();
    // The background model-catalog refresh (`get_model_catalog`) reports
    // here; the loop folds it into the picker catalog and any open picker.
    let (catalog_tx, mut catalog_rx) =
        mpsc::unbounded_channel::<crate::session_ui::CatalogLanding>();
    // Background heartbeat-catalog refreshes (`heartbeats_list` for an
    // open `/heartbeats` view) report here; the loop folds them into the
    // open view.
    let (heartbeats_tx, mut heartbeats_rx) =
        mpsc::unbounded_channel::<crate::session_ui::HeartbeatsUpdate>();
    // The inline auth panel's login flows drive the panel through this
    // channel (progress lines, the URL block, prompts, the team picker,
    // and each flow's settled outcome); the loop owns the receiving side
    // and folds every request into the mounted panel.
    let (auth_panel_tx, mut auth_panel_rx) =
        mpsc::unbounded_channel::<crate::auth_panel::AuthPanelRequest>();
    let (bash_tx, mut bash_rx) = mpsc::unbounded_channel::<crate::session_ui::BashActivityUpdate>();
    // Background factory refreshes (the factory page's watch+graph
    // cadence and the dock count's poll) report here; the loop folds them
    // into the session -- the open page's panels and the dock's count.
    let (factory_tx, mut factory_rx) =
        mpsc::unbounded_channel::<crate::session_ui::FactoryUpdate>();
    let (workflow_tx, mut workflow_rx) = mpsc::unbounded_channel();
    // Background slash-command-catalog refreshes (`get_commands`) report
    // here; the loop folds the session's skill commands into the
    // autocomplete provider.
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
    // A backgrounded `@name message` delivery or worker request reports
    // here; the loop folds it (a failed delivery: an error row, the draft
    // returns; a worker's watch attach seeds its pane).
    let (agent_messages_tx, mut agent_messages_rx) =
        mpsc::unbounded_channel::<crate::session_ui::AgentsUpdate>();
    // A dictation take reports its steps here (recording, transcribing,
    // the transcript or the failure).
    let (dictation_tx, mut dictation_rx) =
        mpsc::unbounded_channel::<crate::dictation::DictationUpdate>();
    // The double-Ctrl+C force-quit guard: the terminal reader observes the
    // pair even while this loop is wedged in a daemon request, and a plain
    // std-thread watchdog enforces the exit deadline without the runtime.
    let exit_guard = ExitGuard::new();

    // The view and the terminal surface come up BEFORE the session attach
    // (TS `init`: `ui.start()` paints the header + editor first, then
    // `rebindCurrentSession` loads the session; the header's model and cwd
    // lines fill in when the connection state loads). The pane paints the
    // startup chrome immediately instead of holding the previous surface
    // (or a blank pane) until the attach snapshot arrives; the transcript
    // itself renders when the snapshot lands -- `rebuild_view`'s dirty flag
    // schedules the first full repaint, so no resize event is ever needed
    // to see the attached session.
    let resolved_theme =
        crate::theme_catalog::load_client_theme(options.client_settings.as_deref(), &options.theme);
    let mut view = AgentView::new(resolved_theme.theme);
    view.editor.enable_predictions();
    view.code_block_indent = options.code_block_indent.clone();
    // The file-completion provider browses the SESSION cwd (TS
    // `createBaseAutocompleteProvider` anchors on `this.getCurrentCwd()`),
    // not the process cwd: the editor constructor's `env::current_dir()`
    // default only matches when the launch directory is the session cwd --
    // the attach flows pass the session's own cwd, and the completion
    // menu must browse the directory the user sees.
    view.editor.set_autocomplete_provider(
        crate::autocomplete::CombinedAutocompleteProvider::from_registry(options.cwd.clone()),
    );
    // The effective binds (user `binds.cfg` over the TS
    // defaults) drive the editor, the pickers, and every hint the view
    // renders (TS `KeybindingsManager.create()` + `setKeybindings`).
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
        // TS constructs the chat TUI with the live `showHardwareCursor`
        // value (interactive-mode.ts `new TUI(..., getShowHardwareCursor())`);
        // the settings menu's toggle updates it in place.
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
        // TS #2709: the interactive-mode constructor assigns the persisted
        // `chatDetail` level (`assignChatDetail(getChatDetail())`), so a
        // chat opens at the level the last Ctrl+O pick saved - and an
        // unset store reads as the collapsed `overview` startup level
        // (the collapse mode: every activity item renders as `details`
        // does, only the thinking hidden; operator directive
        // 2026-09-28).
        view.detail = crate::chat::Detail::from_wire_name(&settings.chat_detail());
    }
    apply_startup_chrome(&mut view, &options);
    // The status line's git segments: probed off the render path, every
    // change folded in by the loop below.
    let mut git_rx = crate::git_placement::watch(options.cwd.clone());
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiInput>();
    // Headless verification runs capture the OSC 52 clipboard channel
    // instead of writing it to the plain pipes.
    let headless = matches!(ui, UiMode::Headless(_));
    // A panic anywhere between the mount below and the deliberate
    // teardown must still hand the terminal back whole: the unwind guard
    // fires the one exit restore while the frame is dying (a set_hook
    // cannot carry this -- tokio catches task panics and the process
    // would live on with a half-restored surface).
    let _surface_restore = crate::exit_restore::SurfaceRestore::armed();
    let mut renderer = Renderer::setup(ui, ui_tx, exit_guard.clone(), &surface_mounted)?;
    // The startup chrome paints before the session loads only for a NEW
    // chat (TS `ui.start()` renders the banner once before the session
    // loads): the startup chrome carries the zero dock a fresh session
    // mounts (`apply_startup_chrome`), so the placeholder frame never
    // reflows when the attach lands. A direct open into an existing
    // session holds the previous surface instead (TS attaches BEFORE
    // the chat mounts -- main.ts and the agents view construct the chat
    // over an already-attached connection whose `getInitialSnapshot`
    // is cached, so the first visible frame is the content): the queued
    // clear rides the first draw's single flush, which carries the
    // complete frame -- no splash flash, no panel appearing late over a
    // half-open view.
    //
    // The same predicate names the surface the opening phase below may
    // repaint: a NEW chat's chrome already mounted (its echo frames
    // paint at the frame scheduler's cadence), while a held surface
    // (a direct open into an existing session) and headless capture
    // runs never paint during the open -- the first draw stays the
    // open's content frame.
    let opening_paints = !headless
        && matches!(
            &options.session,
            SessionSelection::New | SessionSelection::NewChild { .. }
        );
    if opening_paints {
        renderer.draw(&mut view)?;
    }
    // The startup open takes the startup connection.
    //
    // The open runs as a BACKGROUND task: the opening phase below serves
    // keystrokes while it completes. TS `init()` runs `ui.start()` (the
    // input surface is live) and awaits `rebindCurrentSession()` on an
    // already-serving event loop; the port's old shape ran the whole open
    // pipeline before the run loop took its first input, so time-to-type
    // waited on the create, the attach, the dock folds, and every daemon
    // readiness behind them (the operator's input-latency report: first
    // frame 40-52ms, keystroke echo ~250ms later warm, ~0.6-1.6s cold).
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
    // The opening phase: the input surface serves keystrokes while the
    // open task runs (AGENTS.md "Performance and the critical path": the
    // input box mounts and accepts keystrokes without waiting on
    // daemon/kernel/config readiness that is not user-visible work).
    // Editor-level keys echo into the mounted startup chrome at the frame
    // scheduler's cadence; everything else (submits, commands, overlay
    // keys) queues in `pending` -- the same deque the run loop drains --
    // so typed-ahead is delivered, in order, the moment the open lands:
    // never lost, never errored. The open's own result (success or the
    // daemon-refusal arms below) is unchanged; only the WAIT moved off
    // the input path.
    //
    // ORDERING (the contract the headless plans pin): the editor always
    // holds a PREFIX of the user's input stream. The first input that
    // must queue (a submit, an overlay key, a mouse report) parks the
    // echo path for the rest of the phase -- every later input queues
    // behind it, so a typed `H` can never land in the editor ahead of a
    // queued `ctrl+home` the user pressed first.
    let mut pending: VecDeque<UiInput> = VecDeque::new();
    // Base parity for the stash restore (finding #3): a session-reopen
    // launch (Resume/Attach -- the shape that can carry a stashed draft)
    // never accepts typed-ahead into the editor during the open. The
    // fold's `restore_prompt_stash_on_open` gates on the editor being
    // EMPTY, so echoing into it pre-restore would silently consume the
    // restore (the draft stays stashed while the typed-ahead sits in its
    // place). A reopen's typed-ahead queues instead and dispatches
    // through the editor AFTER the fold's restore -- base ordering
    // exactly. A NEW session owns no stash, so its launches keep the
    // echo path (headless new-session plans included: no stash exists to
    // protect).
    let mut echoing = matches!(
        &options.session,
        SessionSelection::New | SessionSelection::NewChild { .. }
    );
    let mut ui_input_closed = false;
    let mut last_render_at: Option<Instant> = None;
    let mut render_deadline: Option<Instant> = None;
    let mut opening_dirty = false;
    let open_outcome = loop {
        tokio::select! {
            // The open completing is the phase's exit; the failure arms
            // below run against the same error exactly as before.
            open_result = &mut open_task => {
                break match open_result {
                    Ok(outcome) => outcome,
                    Err(join_error) => Err(OpenFailure::Open(anyhow::anyhow!(
                        "the session open task failed: {join_error}"
                    ))),
                };
            }
            start_line = async {
                match start_lines.as_mut() {
                    Some(lines) => lines.recv().await,
                    None => std::future::pending::<Option<String>>().await,
                }
            } => {
                match start_line {
                    // The start ended: nothing more comes.
                    None => start_lines = None,
                    Some(told) => {
                        view.push_entry(crate::chat::ChatEntry::Status {
                            text: told.clone(),
                            kind: crate::chat::StatusKind::Info,
                        });
                        told_lines.push(told);
                        // A start that waits for an older daemon's work
                        // may wait long: its line paints now, on a held
                        // surface too.
                        if !headless {
                            renderer.draw(&mut view)?;
                            last_render_at = Some(Instant::now());
                            opening_dirty = false;
                            render_deadline = None;
                        }
                    }
                }
            }
            maybe_input = async {
                if ui_input_closed {
                    std::future::pending::<Option<UiInput>>().await
                } else {
                    ui_rx.recv().await
                }
            } => {
                match maybe_input {
                    None => {
                        // The reader side is gone: park the arm instead of
                        // hot-spinning on the instantly-ready closed
                        // channel while the open task still runs.
                        ui_input_closed = true;
                    }
                    Some(input) => match input {
                        UiInput::Key(key) => {
                            if let Some(id) = crate::keys::key_event_to_id(&key) {
                                // `app.exit` on the empty editor (default
                                // ctrl+d) is the one exit that must not
                                // wait out the open: hand the terminal
                                // back now (the open task dies with the
                                // runtime; the daemon-side create, if it
                                // already ran, leaves a resumable session
                                // exactly like an exit right after the
                                // open). A queue already holding input
                                // keeps the exit's ordering instead: the
                                // exit dispatches with the rest.
                                if view
                                    .editor
                                    .keybindings()
                                    .matches(&id, "app.exit")
                                    && view.editor.get_text().is_empty()
                                    && echoing
                                {
                                    exit_guard.arm_for_exit();
                                    renderer.finish(SurfaceExit::Process, &view);
                                    return Ok(InteractiveOutcome {
                                        frames: Vec::new(),
                                        ..Default::default()
                                    });
                                }
                                // Pure editor keys echo now (the TS
                                // editor path) while the stream is still a
                                // clean prefix -- but only when the
                                // effective keymap leaves the key to the
                                // editor fallback (finding #1): a key the
                                // post-open dispatch would claim for an
                                // app/session action keeps its normal
                                // route, queued behind the open and
                                // dispatched through the full
                                // keymap-aware ladder at the fold, instead
                                // of becoming a stray editor motion (the
                                // misroute: default `left` on the empty
                                // editor is `app.agents.back`, and a
                                // user-bound space or single char runs its
                                // bound action). The first queue parks
                                // the echo path so later keys cannot jump
                                // it.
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
                                    echoing = false;
                                    pending.push_back(UiInput::Key(key));
                                }
                            }
                        }
                        UiInput::Paste(text) => {
                            if echoing {
                                let _ = view.editor.handle_paste(&text);
                                opening_dirty = true;
                            } else {
                                pending.push_back(UiInput::Paste(text));
                            }
                        }
                        // Order-insensitive like a resize: the window moves
                        // now and the echo path stays open.
                        UiInput::Scroll(request) => {
                            view.selection_wheel();
                            view.scroll_viewport(request);
                            opening_dirty = true;
                        }
                        UiInput::Resize => {
                            // Geometry is order-insensitive, so the resize
                            // always applies now: the same update the run
                            // loop's resize arm performs, so the editor lays
                            // its window out against the new row count and
                            // the echo frames below paint at the new
                            // geometry instead of the stale one.
                            if let Ok((_width, height)) = crossterm::terminal::size() {
                                view.set_terminal_rows(height);
                            }
                            view.note_resize();
                            opening_dirty = true;
                        }
                        other => {
                            echoing = false;
                            pending.push_back(other);
                        }
                    },
                }
                // The echo frame coalesces on the run loop's own
                // MIN_RENDER_INTERVAL: a typing burst paints as one
                // frame, a lone key paints immediately.
                if opening_paints && opening_dirty {
                    let now = Instant::now();
                    if last_render_at
                        .is_none_or(|at| now.duration_since(at) >= MIN_RENDER_INTERVAL)
                    {
                        renderer.draw(&mut view)?;
                        last_render_at = Some(now);
                        opening_dirty = false;
                        render_deadline = None;
                    } else {
                        render_deadline =
                            last_render_at.map(|at| at + MIN_RENDER_INTERVAL);
                    }
                }
            }
            // The coalesced echo frame's deadline (armed only while a
            // dirty frame waits out the render interval).
            () = async {
                match render_deadline {
                    Some(deadline) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            }, if render_deadline.is_some() => {
                render_deadline = None;
                renderer.draw(&mut view)?;
                last_render_at = Some(Instant::now());
                opening_dirty = false;
            }
        }
    };
    let (mut events, mut session) = match open_outcome {
        Ok(opened) => opened,
        Err(OpenFailure::Open(error)) => {
            return finish_failed_open(error, &options.session, &exit_guard, renderer, &view);
        }
        Err(OpenFailure::Connect(error)) => {
            return finish_failed_connect(error, &exit_guard, renderer, &mut view, &mut ui_rx)
                .await;
        }
    };
    session.exit_guard = exit_guard.clone();
    // The supervisor reader's death watch: the event channel itself stays
    // open across a supervisor socket loss (the retained sender keeps it
    // alive for direct reader pumps), so this watch is the observable
    // signal the loop's reconnect driver arms on. Taken from the LIVE
    // session client after the open, so the watch names the connection
    // the loop actually serves.
    let mut reader_dead = session.client.reader_dead();
    let mut status = if headless {
        session.osc_sink = crate::clipboard::OscSink::Buffer(Vec::new());
        super::status::StatusLink::new(crate::clipboard::OscSink::Buffer(Vec::new()))
    } else {
        super::status::StatusLink::new(crate::clipboard::OscSink::Stdout)
    };
    // The tray's context usage came in with the attach snapshot, so the
    // open path does not block on a stats fetch.
    // The startup catalog fetch (TS `updateAvailableProviderCount` ->
    // `getConnectionAvailableModels`): failures stay silent and the
    // composition-root snapshot keeps serving the picker.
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
    // The launcher kept a daemon of another build (it had active work, it
    // is newer than this window, or it is another build of this version):
    // say so once.
    if let Some(notice) = eukhe_client::daemon_build::kept_daemon_notice(
        eukhe_client::daemon_build::Build::THIS,
        session.client.daemon_build(),
    ) {
        view.push_entry(crate::chat::ChatEntry::Status {
            text: format!("Warning: {notice}"),
            kind: crate::chat::StatusKind::Warning,
        });
        session.dirty = true;
    }
    // A theme that failed to load paints the default, and an unreadable
    // binds.cfg binds the defaults only; the reasons land once the attach
    // rebuilt the transcript.
    session.warning_rows(&resolved_theme.warnings, &mut view);
    let binds_warnings = view.editor.keybindings().warnings().to_vec();
    session.warning_rows(&binds_warnings, &mut view);
    if let Some(notice) = check_tmux_keyboard_setup().await {
        view.push_entry(crate::chat::ChatEntry::Status {
            text: format!("Warning: {notice}"),
            kind: crate::chat::StatusKind::Warning,
        });
        session.dirty = true;
    }
    // TS `maybeWarnAboutAnthropicSubscriptionAuth()` at startup (#2645):
    // the ban-risk warning when the session opens on an Anthropic
    // subscription credential.
    if let Some(provider) = session.current_model_provider().await {
        session
            .maybe_warn_anthropic_subscription_auth_if_subscribed(
                Some(provider.as_str()),
                &mut view,
            )
            .await;
    }
    // TS `restorePromptStashOnOpen`: a draft stashed on the way out (a
    // previous chat view of this session left via the agents view or a
    // switch) returns to the editor when its chat reopens.
    session.restore_prompt_stash_on_open(&mut view);
    // An update the launch check staged: its notice, once per process. The
    // watch is taken first, so one staged after the look below still
    // arrives on it.
    let mut staged_update = options.restart.as_ref().map(|restarter| restarter.staged());
    let mut follow_up = super::prediction::FollowUp::default();
    session.show_update_notice(&mut view);
    // Whether the headless plan completed (the plan's final
    // `HeadlessDone`; the run loop's idle gate ends the run on it).
    let mut headless_done = false;
    // The settle bound's deadline, armed once the plan completes (the
    // gate below ends the run on a full settle; the bound ends it with a
    // named error when a member never drains -- see
    // [`HEADLESS_SETTLE_TIMEOUT_MS`]).
    let mut headless_settle_deadline: Option<Instant> = None;
    // Whether the settle gate is waiting out a member: the quiet
    // tick's wake condition reads it (the gate re-checks each
    // wake -- see the gate below).
    let mut headless_settle_pending = false;
    if let Some(initial) = &options.initial_message {
        session
            .submit_prompt(initial, crate::session_ui::SubmitBehavior::Steer, &mut view)
            .await?;
    }

    // The fold's first frame must land before the opening phase's
    // typed-ahead queue dispatches: base painted it between the fold and
    // the first input (the select round-trip owns one frame per
    // iteration), and a pre-loaded queue would otherwise starve it -- the
    // queued inputs would paint only their own deltas over a state the
    // verifier never saw rendered.
    if !pending.is_empty() && session.dirty {
        if renderer.is_terminal() {
            renderer.draw(&mut view)?;
        } else {
            renderer.render_headless(&mut session, &mut view);
        }
        session.dirty = false;
    }
    status.sync(&session, &view)?;

    // `pending` rides in from the opening phase: typed-ahead inputs
    // queued behind the open dispatch first, in order.
    let mut last_bash_refresh = Instant::now();
    let mut last_factory_refresh = Instant::now();
    // The frame scheduler (TS `requestRender` + `scheduleRender`): state
    // changes coalesce, and the loop paints at most one frame per
    // MIN_RENDER_INTERVAL_MS. `last_render_at` is `None` before the first
    // frame, `render_deadline` is armed while a dirty frame waits out the
    // interval.
    let mut last_render_at: Option<Instant> = None;
    let mut render_deadline: Option<Instant> = None;
    let mut quiet_tick_deadline: Option<Instant> = None;
    let mut anim_started: Option<Instant> = None;
    // The spinner phase painted by the last frame (`usize::MAX` before the
    // first): a quiet turn only dirties when the 80ms phase advances, not
    // on every loop tick.
    let mut last_pulse_phase: usize = usize::MAX;
    // Whether the Ctrl+C exit hint painted a frame that the expiry must
    // clear (TS `showCtrlCExitHint`'s timer repaints it away; without the
    // flag the loop cannot tell an armed hint from one that just
    // expired between iterations).
    let mut hint_painted = false;
    let mut running = true;
    let mut wait_idle_deadline: Option<Instant> = None;
    // The headless `SubmitAndSettle` barrier's target and deadline.
    let mut settle_target: Option<(u64, Instant)> = None;
    // The headless render barrier's armed state: its deadline, and the
    // frames captured at arming (the `WaitRender` condition scans only
    // frames rendered after the barrier became the queue's head, so a
    // needle that already scrolled out of an older frame still satisfies
    // it; `WaitGone` checks only the newest frame).
    let mut wait_render_deadline: Option<Instant> = None;
    let mut wait_render_baseline: usize = 0;
    // The reconnect loop after a daemon loss or an announced closing.
    // Retry with backoff inside the driver's window; each attempt
    // reattaches by durable session id (the supervisor queues the attach
    // behind any
    // restore still in flight). UI input keeps flowing while reconnecting,
    // so the user can leave with Ctrl+C instead of riding out the window.
    let mut reconnect: Option<ReconnectLoop> = None;
    // The in-flight reconnect attempt's connect leg (spawned off the loop,
    // so the attempt's connect+hello wait never blocks UI input or the
    // render; the reattach leg runs inline on the loop under its own
    // bound).
    let mut reconnect_connect: Option<ReconnectConnect> = None;
    // Mirrors `reconnect_connect`'s in-flight state as a plain copy so the
    // tick arm's future can park without borrowing the attempt receiver
    // (the attempt arm owns its mutable borrow).
    let mut reconnect_attempt_in_flight = false;
    // The reader-death watch is one-shot: once the loss is handled, the
    // arm parks so the closed watch cannot hot-spin the select loop.
    let mut reader_loss_handled = false;
    // The supervisor connection died while a live direct link kept serving
    // the session: the full reconnect driver heals the supervisor, and the
    // loss stays retained until a reattach lands, so a direct link that
    // dies after the driver ended arms a new full driver instead of the
    // session-plane retry loop, which would ride a dead supervisor.
    let mut supervisor_lost = false;
    // Set once the event channel has returned None (a closed connection's
    // recv() resolves None instantly and forever -- see the events arm).
    let mut events_closed = false;
    // The session re-attach driver: armed when the direct worker link dies
    // (a killed or crashed worker); it re-attaches through the supervisor
    // so the respawned worker serves the session again.
    let mut session_reconnect: Option<SessionReconnect> = None;

    'run: while running {
        follow_up.observe(&session, &mut view, &options);
        // Drain the whole queued input batch in this one iteration (TS
        // `handleInput` dispatches every event of a stdin chunk, then
        // schedules one render): a burst of wheel turns or held keys
        // applies as one batch instead of one full-layout render pass per
        // event, and an exit key queued behind a burst lands in the same
        // batch -- the loop never spends its cycles behind a backlog the
        // user cannot escape. A WaitIdle step is a barrier: it stays at the
        // head of the queue until the turn finishes (or its deadline),
        // holding everything queued behind it.
        let mut inputs_pending = !pending.is_empty();
        while inputs_pending {
            if let Some(UiInput::WaitIdle { timeout_ms }) = pending.front() {
                let timeout_ms = *timeout_ms;
                // The barrier reads idle only with no turn, nothing parked or
                // starting, and no submit round trip armed (see
                // `wait_idle_holds`).
                let submits = session.prompt_submits_in_flight();
                if wait_idle_holds(session.turn_active, &view.queued, submits) {
                    if wait_idle_deadline.is_none() {
                        wait_idle_deadline =
                            Some(Instant::now() + Duration::from_millis(timeout_ms));
                    } else if Instant::now() > wait_idle_deadline.unwrap() {
                        wait_idle_deadline = None;
                        pending.pop_front();
                        session.note("timed out waiting for the turn to finish", &mut view);
                    }
                    // The barrier holds the batch: the queued inputs stay
                    // until the turn delivers them.
                    inputs_pending = false;
                } else {
                    wait_idle_deadline = None;
                    pending.pop_front();
                }
            } else if let Some((text, timeout_ms)) = match pending.front() {
                Some(UiInput::SubmitAndSettle { text, timeout_ms }) => {
                    Some((text.clone(), *timeout_ms))
                }
                _ => None,
            } {
                // The supervisor races its response and event queues in
                // one select, so the response arriving proves nothing:
                // hold until this run has processed the settled sequence.
                let Some((settled, deadline)) = settle_target else {
                    match settled_sequence(
                        &session.client,
                        session.active_session_id.clone(),
                        text,
                        timeout_ms,
                    )
                    .await
                    {
                        Ok(settled) => {
                            settle_target =
                                Some((settled, Instant::now() + Duration::from_millis(timeout_ms)));
                        }
                        Err(error) => {
                            session.note(&format!("settle barrier failed: {error:#}"), &mut view);
                            pending.pop_front();
                        }
                    }
                    continue;
                };
                if session.last_event_sequence >= settled {
                    settle_target = None;
                    pending.pop_front();
                } else if Instant::now() > deadline {
                    session.note("timed out waiting for the turn to settle", &mut view);
                    settle_target = None;
                    pending.pop_front();
                } else {
                    inputs_pending = false;
                }
            } else if let Some((needle, timeout_ms, present)) = match pending.front() {
                Some(UiInput::WaitRender { needle, timeout_ms }) => {
                    Some((needle.clone(), *timeout_ms, true))
                }
                Some(UiInput::WaitGone { needle, timeout_ms }) => {
                    Some((needle.clone(), *timeout_ms, false))
                }
                _ => None,
            } {
                // The render barrier: `WaitRender` holds until a frame
                // rendered after arming contains the needle (daemon-driven
                // rows land on the loop's event/tick cadence, so this rides
                // out any load latency instead of a fixed wall-clock
                // window); `WaitGone` holds until the newest frame cleared
                // it. Frames captured before the barrier reached the queue
                // head never satisfy it -- the baseline is recorded at
                // arming and only subsequent frames count, except for the
                // newest frame at arming time (the current state: a
                // condition that already holds pops immediately instead of
                // stalling on a repaint that may never come). Like the
                // idle barrier it holds the whole queued batch behind it,
                // and its timeout pops with a note (the note never embeds
                // the needle: the note row renders into frames, and quoting
                // the needle would make a timed-out wait satisfy the very
                // condition that failed).
                let current_state_ok = renderer.headless_frames().is_some_and(|frames| {
                    frames
                        .last()
                        .is_some_and(|frame| frame.contains(needle.as_str()) == present)
                });
                if wait_render_deadline.is_none() {
                    if current_state_ok {
                        pending.pop_front();
                    } else {
                        wait_render_baseline =
                            renderer.headless_frames().map_or(0, <[String]>::len);
                        wait_render_deadline =
                            Some(Instant::now() + Duration::from_millis(timeout_ms));
                        inputs_pending = false;
                    }
                } else {
                    let satisfied = renderer.headless_frames().is_some_and(|frames| {
                        if present {
                            frames
                                .get(wait_render_baseline..)
                                .unwrap_or_default()
                                .iter()
                                .any(|frame| frame.contains(needle.as_str()))
                        } else {
                            !frames
                                .last()
                                .is_some_and(|frame| frame.contains(needle.as_str()))
                        }
                    });
                    if satisfied {
                        wait_render_deadline = None;
                        pending.pop_front();
                    } else if Instant::now() > wait_render_deadline.unwrap() {
                        wait_render_deadline = None;
                        pending.pop_front();
                        session.note(
                            if present {
                                "timed out waiting for the headless render condition"
                            } else {
                                "timed out waiting for the headless render to clear"
                            },
                            &mut view,
                        );
                    } else {
                        // The barrier holds the batch while the render
                        // catches up.
                        inputs_pending = false;
                    }
                }
            } else if let Some(input) = pending.pop_front() {
                session.dirty = true;
                if matches!(
                    input,
                    UiInput::Key(_) | UiInput::Paste(_) | UiInput::Submit(_)
                ) {
                    status.user_acted(&session);
                    follow_up.cancel();
                }
                match input {
                    // The text selection sees the key first: the copy key
                    // over a shown selection copies it again, and an Esc
                    // that cleared a shown selection is spent there.
                    UiInput::Key(key) => match view.selection_key(&key) {
                        SelectionKey::Spent => {}
                        SelectionKey::Copy(text) => session.copy_selection(&text, &mut view),
                        SelectionKey::Pass => {
                            let handled = session.handle_key(key, &mut view, &mut running).await;
                            surface_request_error(&mut session, &mut view, handled)?;
                            hand_terminal_to_requests(&mut session, &mut view, &mut renderer).await;
                            // The `/mcp` view resolved to an auth request (its
                            // Enter on a connection, or the pasteable service's
                            // paste flow): mount the inline auth panel and spawn
                            // the client auth command against it -- the
                            // typed-command arg path is gone, so the view never
                            // resolves through a submitted `/mcp <args>`
                            // string, and no flow touches the terminal.
                            if session.pending_mcp_auth() {
                                session.run_mcp_auth(&mut view);
                            }
                        }
                    },
                    UiInput::Paste(text) => {
                        // The inline auth panel owns the frame: the paste
                        // lands in its field, never in the editor behind
                        // it.
                        if view.auth_panel.is_some() {
                            session.paste_to_auth_panel(&text, &mut view);
                        } else {
                            session.handle_paste(&text, &mut view);
                        }
                    }
                    // The headless plan's pause step: the queued keystroke
                    // batch ahead of this barrier is fully handled, so the
                    // parked suggestions materialize now -- the same state the
                    // terminal loop's 50 ms idle tick produces after a real
                    // user pauses typing.
                    UiInput::SettleIdle => {
                        session.materialize_editor_autocomplete(&mut view);
                    }
                    UiInput::Submit(text) => {
                        // No submitted text needs the terminal: the
                        // `/mcp` typed-arg form is gone (its login flow
                        // resolved through the view's own auth seam above).
                        let dispatched = session
                            .submit_prompt(
                                &text,
                                crate::session_ui::SubmitBehavior::Steer,
                                &mut view,
                            )
                            .await;
                        if let Err(error) = dispatched {
                            // TS: a rejected submission surfaces the `! Error`
                            // row and keeps the client mounted with the draft
                            // restored -- a failed prompt never exits the UI.
                            session.error_row(&format!("{error:#}"), &mut view);
                            view.editor.set_text(&text);
                            session.dirty = true;
                        }
                    }
                    UiInput::HeadlessDone => headless_done = true,
                    UiInput::WaitRender { .. } | UiInput::WaitGone { .. } => {
                        unreachable!("render barrier handled above")
                    }
                    UiInput::Scroll(request) => {
                        view.selection_wheel();
                        view.scroll_viewport(request);
                    }
                    UiInput::Mouse(mouse) => {
                        if let Some(text) =
                            view.selection_mouse(mouse.kind, mouse.column, mouse.row)
                        {
                            session.copy_selection(&text, &mut view);
                        }
                    }
                    UiInput::Resize => {
                        // The editor lays its window out against the new row
                        // count. The scrollback stays as it is: the next
                        // frame redraws only the live area at the new size
                        // (fullscreen paints again in full).
                        if let Ok((_width, height)) = crossterm::terminal::size() {
                            view.set_terminal_rows(height);
                        }
                        view.note_resize();
                    }
                    UiInput::WaitIdle { .. } | UiInput::SubmitAndSettle { .. } => {
                        unreachable!("barrier handled above")
                    }
                }
                // Paint the handled input in this iteration: the select below can
                // otherwise wait out its 50ms tick before the next draw, and
                // that wait is felt directly as keystroke-to-render lag.
                // A handoff paints nothing: the next surface owns the
                // terminal (TS `returnToAgentsView` hands it over without a
                // final repaint), so the chat's last layout is dead work
                // that only delays the switch.
                // A burst still queued behind this input paints once at its
                // end (the frame gate below the drain), not per key -- except
                // ahead of a session switch the input asked for (`/new`,
                // `app.session.new`): TS clears the submitted text and
                // renders while `handleClearCommand` awaits, so the
                // submitted `/new` and its menu never stay on screen for
                // the length of the create and attach.
                let new_session = session.take_new_session_request();
                if renderer.is_terminal() && (pending.is_empty() || new_session.is_some()) {
                    if !session.open_agents_view && session.pending_selection.is_none() {
                        // The inline paint must reflect tray state the
                        // handled key just armed (the Ctrl+C exit hint:
                        // TS `showCtrlCExitHint` requestRender's on the
                        // key). The loop's refresh below the select only
                        // reaches the frame gate, and the inline paint
                        // clears `dirty` -- an idle terminal would
                        // otherwise never show the armed hint.
                        view.chrome.tray_override = session.tray_override(&view);
                        renderer.draw(&mut view)?;
                        // The frame scheduler's bookkeeping follows the
                        // inline paint: the 16ms gate below now measures its
                        // interval from this frame, and a paint satisfied
                        // any armed deadline.
                        last_render_at = Some(Instant::now());
                        last_pulse_phase = view.pulse_frame;
                        render_deadline = None;
                    }
                    session.dirty = false;
                }
                if let Some(request) = new_session {
                    if !renderer.is_terminal() {
                        // The headless capture records the same frame.
                        view.chrome.tray_override = session.tray_override(&view);
                        renderer.render_headless(&mut session, &mut view);
                    }
                    let started = session.start_new_session(request, &mut view).await;
                    surface_request_error(&mut session, &mut view, started)?;
                }
                // An exit key must not wait out the select tick before the
                // bounded shutdown path runs.
                if !running {
                    break;
                }
                // `exit_requested` is the same leave-now signal (agents-back,
                // `/resume`, `/exit`): in terminal mode the teardown below must
                // run this iteration, not after the select's 50ms idle tick
                // parks the loop -- that park reads directly as switch latency
                // (TS's event loop leaves on the key). A HANDOFF takes the
                // leave now: the bare `break` below only leaves the
                // input-drain loop, and the select after it parks the exit
                // for the tick -- measured as ~50ms of chat->agents switch
                // latency on every handoff. The handoff's next surface owns
                // the terminal (the chat's live area is cleared), so nothing the
                // tail pass paints can reach the user. A non-handoff exit
                // (`/exit`, `/quit`) keeps the tail pass: its frame gate
                // paints the final chat frame the exit's main-screen flush
                // shows. Headless runs keep the tail pass so captured
                // frames stay identical.
                if renderer.is_terminal()
                    && session.exit_requested
                    && (session.open_agents_view || session.pending_selection.is_some())
                {
                    break 'run;
                }
                if session.exit_requested && renderer.is_terminal() {
                    break;
                }
                // Headless input keeps the one-step-per-iteration order the
                // plans were written against: every step renders before the
                // next applies (a plan step is not a terminal burst, and the
                // captured frame sequence IS the verifier evidence -- a
                // batched drain would collapse intermediate states like the
                // expanded compaction block or an open panel out of the
                // capture). The terminal path keeps the full batch
                // drain, the input-starvation fix.
                if !renderer.is_terminal() {
                    inputs_pending = false;
                }
            } else {
                // The batch drained: everything queued was handled in this
                // one pass (TS dispatches a stdin chunk's events the same
                // way). Without this arm the drain loop would spin on the
                // empty queue -- the select below would never run again,
                // starving every render and input after the first batch
                // (the trapped, 90%+ CPU state the dogfood hit).
                inputs_pending = false;
            }
        }
        status.sync(&session, &view)?;
        // The headless exit gate: the plan completed, and the run ends
        // once every settle member drains (an inline auth flow in flight
        // holds the run open like an active turn -- the headless harness
        // must not finish before its outcome rows land; a live terminal
        // never ends
        // the run on its own). The members are snapshotted so the bound
        // below can name exactly what stuck.
        let settle = headless_done.then(|| {
            HeadlessSettle::snapshot(&session, &view, pending.len(), wait_idle_deadline.is_some())
        });
        if let Some(settle) = settle {
            if settle.settled() {
                break;
            }
            // The settle bound: the gate's wait is the harness's only
            // unbounded one (TS exits the process at shutdown and lets
            // in-flight work dangle), so a member that never drains
            // fails the run with its name instead of wedging the test
            // binary forever (the CI wedge family: a 30-45min job
            // budget with no failure row).
            headless_settle_pending = true;
            let deadline = headless_settle_deadline.get_or_insert_with(|| {
                Instant::now() + Duration::from_millis(HEADLESS_SETTLE_TIMEOUT_MS)
            });
            if Instant::now() >= *deadline {
                anyhow::bail!(
                    "the headless run's settle did not complete within {}ms of the plan's completion: {}",
                    HEADLESS_SETTLE_TIMEOUT_MS,
                    settle.blockers().join("; ")
                );
            }
        }

        // An exit key must not wait out the select: the loop condition
        // consumes `running`/`exit_requested` at the NEXT wake, and the
        // input batch's bare `break` only leaves the batch -- the select
        // after it parks the exit (the old unconditional quiet tick was
        // the guaranteed <=50ms wake; with the tick parked on idle work,
        // an exit on an otherwise idle surface would wait for whatever
        // timer happens to be armed). The frame arm is the one that can
        // wake now, so a pending exit takes it immediately: the tail
        // pass paints its final frame and the loop condition runs within
        // the same iteration, strictly sooner than the tick ever did.
        if (!running || session.exit_requested)
            && render_deadline.is_none_or(|deadline| deadline > Instant::now())
        {
            render_deadline = Some(Instant::now());
        }
        // The frame-wake inventory: every pending-work state whose
        // observation needs a loop iteration arms the frame deadline
        // here, pre-select -- the states the old unconditional tick
        // used to observe implicitly. A dirty frame (the open's first
        // paint; a keystroke's toast or hint) must not park behind a
        // select that has no other wake: the frame gate that paints
        // it runs at the iteration's tail. The headless barriers'
        // deadlines re-check at the loop top, and the hint/toast
        // expiry arms live HERE, not after the frame gate (a parked
        // select would never reach a post-gate arm; a paint's
        // deadline wipe only happens after the wake already fired,
        // and the next iteration re-arms while the state persists).
        // A frame the off-screen check rejected was not written (the
        // writer logged it): a toast shows it, with the next frame.
        if crate::app::show_rejection(&mut view) {
            session.dirty = true;
        }
        // Streamed text still behind its pace needs the next frame.
        if view.is_pacing() {
            session.dirty = true;
        }
        if session.dirty && render_deadline.is_none() {
            render_deadline = Some(Instant::now());
        }
        for deadline in [
            wait_idle_deadline,
            wait_render_deadline,
            settle_target.map(|(_, deadline)| deadline),
        ]
        .into_iter()
        .flatten()
        {
            if render_deadline.is_none_or(|armed| deadline < armed) {
                render_deadline = Some(deadline);
            }
        }
        if let Some(expiry) = session.ctrl_c_hint_expiry() {
            if render_deadline.is_none_or(|armed| expiry < armed) {
                render_deadline = Some(expiry);
            }
        }
        if let Some(expiry) = view.toasts.next_expiry() {
            if render_deadline.is_none_or(|armed| expiry < armed) {
                render_deadline = Some(expiry);
            }
        }
        // The animating loader's next phase boundary: every paint clears
        // the deadline it satisfied, and the boundary is the only wake a
        // quiet turn has between stream events (a running tool, a
        // provider gap, silent thinking) -- without this arm the select
        // parked until the 2s bash-activity poll, freezing the spinner
        // and skipping whole seconds of the elapsed counter.
        if let Some(started) = anim_started {
            let next = next_spinner_deadline(started, Instant::now());
            if render_deadline.is_none_or(|armed| next < armed) {
                render_deadline = Some(next);
            }
        }
        let was_active = session.turn_active;
        // The quiet tick's arming state, snapshotted before the select:
        // parked autocomplete requests are the work the tick exists for,
        // and the arm future reads these locals instead of borrowing the
        // surface.
        let autocomplete_pending = view.editor.has_pending_autocomplete();
        let bash_refresh_wanted = session.kernel_bash_supported();
        let factory_refresh_wanted =
            session.factory_activity_supported() || session.workflow_activity_supported();
        // A settle waiting out a member is pending work like the
        // autocomplete park: the gate runs at the loop top, so its
        // re-check (and the settle bound's expiry) needs this arm's
        // wake -- a fully quiet select would otherwise park the
        // settle forever, and the bound itself fires only on an
        // iteration. Terminal runs never arm it (`headless_done`
        // exists only on the headless harness).
        let settle_recheck_wanted = headless_done && headless_settle_pending;
        // The window anchors at the first iteration that sees pending
        // work: another arm's wake (a stream frame, a spinner phase) must
        // not restart it, or a streaming reply starves the parked request.
        quiet_tick_deadline = if autocomplete_pending || settle_recheck_wanted {
            quiet_tick_deadline.or_else(|| Some(Instant::now() + QUIET_TICK_INTERVAL))
        } else {
            None
        };
        tokio::select! {
            maybe_event = async {
                // A closed channel's recv() resolves None instantly and
                // forever; while the reconnect driver owns the run
                // that always-ready arm would hot-spin the loop and starve
                // the tokio timers (the reconnect tick, the frame
                // deadline). Park the arm instead: the tick drives the
                // retries until the successor connection replaces the
                // channel.
                if events_closed && reconnect.is_some() {
                    std::future::pending::<()>().await;
                }
                events.recv().await
            } => {
                                if let Some(event) = maybe_event {
                    session.apply_client_event(event, &mut view);
                    // Batch the rest of the queued frames before this
                    // iteration's render: a stream burst applies as one
                    // transcript pass instead of one full re-layout per
                    // frame (a replay-scale ingest renders once per
                    // batch, not once per row).
                    while let Ok(event) = events.try_recv() {
                        session.apply_client_event(event, &mut view);
                    }
                    // A succeeded compaction rebuilt the durable
                    // transcript: replace the view's chat with it, and
                    // refresh the tray usage the same way a settled
                    // turn does (TS refreshes after "a turn or
                    // compaction completes" -- post-compaction usage is
                    // unknown until the next assistant response).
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
                    // A `session_binding` supersede notice: the session
                    // lives under a new active id, so re-attach to it -
                    // event routing follows the attach, and the
                    // transcript rebuilds from the snapshot (silent, no
                    // banner). A failed re-attach changes nothing: the
                    // new attach never landed, so the pane keeps its
                    // current id and subscription (the old one detaches
                    // only after a new attach succeeds); the next
                    // supersede notice or the submit-path retry
                    // re-attaches once a worker can serve the session.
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
                    // An announced closing arms the bounded shutdown
                    // recovery (TS #2458): no-op unless the notice says
                    // the daemon itself is going down.
                    arm_shutdown_recovery(
                        &mut session,
                        &mut view,
                        &mut reconnect,
                        &mut session_reconnect,
                    );
                    // A dead direct worker link arms the session
                    // re-attach driver (TS `connection_status:
                    // "reconnecting"`): the warning row rides the chat
                    // while the driver retries the attach.
                    if session_reconnect.is_none() {
                        if let Some(lost) = session.transport_lost.take() {
                            // A supervisor loss retained while the direct
                            // link lived: the supervisor client is dead,
                            // so the session-plane retry loop could never
                            // restore it -- the full reconnect driver
                            // replaces the client and reattaches.
                            if supervisor_lost && reconnect.is_none() {
                                session.note_as(
                                    "the daemon connection closed -- reconnecting...",
                                    crate::chat::StatusKind::Warning,
                                    &mut view,
                                );
                                reconnect = Some(ReconnectLoop::start_lost());
                                supervisor_lost = false;
                            } else if reconnect.is_some() {
                                // TS #2458: a full reconnect driver (the
                                // announced shutdown's recovery or the
                                // hiccup loop) owns the run -- the
                                // dead direct link joins it instead of
                                // racing a session-plane retry through a
                                // supervisor it cannot reach.
                            } else {
                                session.note_as(
                                    "Daemon connection lost; reconnecting...",
                                    crate::chat::StatusKind::Warning,
                                    &mut view,
                                );
                                session_reconnect = Some(SessionReconnect::start(&lost));
                            }
                            session.dirty = true;
                        }
                    }
                } else {
                    events_closed = true;
                    if arm_shutdown_recovery(
                        &mut session,
                        &mut view,
                        &mut reconnect,
                        &mut session_reconnect,
                    ) {
                        // TS #2458: the announced closing owns the
                        // recovery, not the hiccup loop.
                    } else if reconnect.is_some() {
                        // Already reconnecting: the dead channel's
                        // terminal None frames are expected.
                    } else {
                        // An unexpected connection loss is a daemon
                        // hiccup, not a session end: the pane keeps its
                        // transcript and retries with a bounded window
                        // and backoff. The user can leave at any point;
                        // the window expires into the honest exit note.
                        session.note_as(
                            "the daemon connection closed -- reconnecting...",
                            crate::chat::StatusKind::Warning,
                            &mut view,
                        );
                        reconnect = Some(ReconnectLoop::start_lost());
                        session.dirty = true;
                    }
                }
                for note in deferred_prompt_notes.drain(..) {
                    session.apply_prompt_outcome(note, &mut view).await?;
                }
            }
            reader_death = async {
                // One-shot: after the loss is handled (or suppressed), park
                // the arm -- the watch stays closed for the rest of the run
                // and a ready arm would hot-spin the select.
                if reader_loss_handled {
                    std::future::pending::<()>().await;
                }
                reader_dead.changed().await
            } => {
                reader_loss_handled = true;
                if reader_death.is_ok() && *reader_dead.borrow_and_update() {
                    // A shutdown close frame can race this signal (the
                    // reader emits the frame, then dies -- the unbiased
                    // select may run this arm first): drain every frame the
                    // reader already delivered -- a pending `daemon_closing`
                    // sets the closing notice -- before deciding, so the
                    // shutdown recovery owns the run and the loss driver
                    // never takes over from it.
                    while let Ok(event) = events.try_recv() {
                        session.apply_client_event(event, &mut view);
                    }
                    if arm_shutdown_recovery(
                        &mut session,
                        &mut view,
                        &mut reconnect,
                        &mut session_reconnect,
                    ) {
                        // The announced closing owns the recovery (TS
                        // #2458): the supervisor socket's death joins its
                        // driver -- the direct link below must not retain
                        // the loss behind it.
                    } else if session.client.direct_session_id().is_some() {
                        // A supervisor socket loss while a live direct link
                        // still serves the session: session-plane commands
                        // ride the link, but the workers lose their
                        // supervisor, so the full reconnect driver heals
                        // it (it relaunches a lost supervisor) while the
                        // link keeps serving the pane. The retained loss
                        // hands the recovery to a new driver if the link
                        // dies after this one ended.
                        supervisor_lost = true;
                        if reconnect.is_none() {
                            session.note_as(
                                "the daemon connection closed -- reconnecting...",
                                crate::chat::StatusKind::Warning,
                                &mut view,
                            );
                            reconnect = Some(ReconnectLoop::start_lost());
                        }
                        session.dirty = true;
                    } else if session_reconnect.is_some() {
                        // The direct link already died and the session-plane
                        // driver is retrying through the NOW-DEAD
                        // supervisor: stop it (it would ride a dead client)
                        // and hand the recovery to the full driver.
                        session_reconnect = None;
                        if reconnect.is_none() {
                            session.note_as(
                                "the daemon connection closed -- reconnecting...",
                                crate::chat::StatusKind::Warning,
                                &mut view,
                            );
                            reconnect = Some(ReconnectLoop::start_lost());
                        }
                        session.dirty = true;
                    } else if reconnect.is_none() {
                        session.note_as(
                            "the daemon connection closed -- reconnecting...",
                            crate::chat::StatusKind::Warning,
                            &mut view,
                        );
                        reconnect = Some(ReconnectLoop::start_lost());
                        session.dirty = true;
                    }
                    // The prompt outcomes deferred behind the drained
                    // frames fold in now, after the loss decision -- the
                    // events arm's order. Nothing else would fold them:
                    // the drain emptied the queue they waited on, the
                    // retained event sender keeps the channel open with
                    // nothing left to wake the events arm, and the
                    // recovery swaps the channel, so a note left parked
                    // held its submit in flight for the rest of the run.
                    for note in deferred_prompt_notes.drain(..) {
                        session.apply_prompt_outcome(note, &mut view).await?;
                    }
                }
            }
            maybe_input = async {
                // The headless driver drops its sender after HeadlessDone.
                // A closed recv is always ready and would starve turn events
                // while the final submitted prompt is still settling.
                if headless_done {
                    std::future::pending::<Option<UiInput>>().await
                } else {
                    ui_rx.recv().await
                }
            } => {
                if let Some(input) = maybe_input {
                    // A keystroke restarts the window: the rest of a typed
                    // burst (a command plus its Enter) applies before a
                    // parked request materializes.
                    if matches!(input, UiInput::Key(_) | UiInput::Paste(_)) {
                        quiet_tick_deadline = None;
                    }
                    pending.push_back(input);
                    // A burst (typed text without bracketed paste, held
                    // keys) joins this batch whole: the drain applies it
                    // and paints once, instead of one frame per key.
                    if renderer.is_terminal() {
                        while let Ok(more) = ui_rx.try_recv() {
                            pending.push_back(more);
                        }
                    }
                }
            }
            maybe_note = notes_rx.recv() => {
                if let Some(note) = maybe_note {
                    session.apply_background_note(note, &mut view);
                }
            }
            maybe_compaction_abort = compaction_abort_rx.recv() => {
                if let Some(outcome) = maybe_compaction_abort {
                    session.apply_compaction_abort_outcome(outcome, &mut view);
                }
            }
            maybe_reload = reload_rx.recv() => {
                if let Some(outcome) = maybe_reload {
                    session.apply_reload_outcome(outcome, &mut view).await;
                }
            }
            maybe_catalog = catalog_rx.recv() => {
                if let Some(update) = maybe_catalog {
                    session.apply_catalog_landing(update, &mut view);
                }
            }
            maybe_auth_panel = auth_panel_rx.recv() => {
                if let Some(request) = maybe_auth_panel {
                    session.apply_auth_panel_request(request, &mut view).await;
                }
            }
            maybe_heartbeats = heartbeats_rx.recv() => {
                if let Some(update) = maybe_heartbeats {
                    session.apply_heartbeat_update(update, &mut view);
                }
            }
            maybe_bash = bash_rx.recv() => {
                if let Some(update) = maybe_bash {
                    session.apply_bash_activity(update, &mut view);
                }
            }
            Some(update) = workflow_rx.recv() => session.apply_workflow_update(update, &mut view),
            maybe_factory = factory_rx.recv() => {
                if let Some(update) = maybe_factory {
                    session.apply_factory_update(update, &mut view);
                }
            }
            maybe_commands = commands_rx.recv() => {
                if let Some(update) = maybe_commands {
                    session.apply_command_catalog(update, &mut view);
                }
            }
            maybe_chat_view = chat_view_rx.recv() => {
                if let Some(update) = maybe_chat_view {
                    session.apply_chat_view(update, &mut view);
                }
            }
            maybe_memory_tree = memory_tree_rx.recv() => {
                if let Some(update) = maybe_memory_tree {
                    session.apply_memory_tree_update(update, &mut view);
                }
            }
            maybe_agent_message = agent_messages_rx.recv() => {
                if let Some(outcome) = maybe_agent_message {
                    session.apply_agents_update(outcome, &mut view);
                }
            }
            suggestion = follow_up.receive() => {
                if let Some(text) = suggestion {
                    view.editor.set_prediction(Some(text));
                    session.dirty = true;
                }
            }
            maybe_dictation = dictation_rx.recv() => {
                if let Some(update) = maybe_dictation {
                    session.apply_dictation_update(update, &mut view);
                }
            }
            Some(placement) = git_rx.recv() => {
                if view.chrome.git != placement {
                    view.chrome.git = placement;
                    session.dirty = true;
                }
            }
            staged = async {
                match staged_update.as_mut() {
                    Some(watch) => watch.changed().await,
                    None => std::future::pending().await,
                }
            } => {
                match staged {
                    Ok(()) => session.show_update_notice(&mut view),
                    // The seam dropped its sender: nothing more is staged.
                    Err(_) => staged_update = None,
                }
            }
            maybe_prompt = prompt_rx.recv() => {
                if let Some(note) = maybe_prompt {
                    if events.is_empty() {
                        // Protocol corruption stays fatal exactly like the
                        // inline submit's ladder (the handle-key catch's
                        // "everything else" arm).
                        session.apply_prompt_outcome(note, &mut view).await?;
                    } else {
                        deferred_prompt_notes.push(note);
                    }
                }
            }
            _reconnect_tick = async {
                // Park the tick while an attempt is in flight: the armed
                // `next_attempt` is in the past (the attempt consumed it),
                // so an unparked tick would resolve instantly and
                // busy-spin the loop for the attempt's duration.
                if reconnect_attempt_in_flight {
                    std::future::pending::<()>().await;
                }
                match reconnect.as_ref() {
                    Some(state) => tokio::time::sleep_until(state.next_attempt).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                if reconnect_connect.is_some() {
                    continue;
                }
                let (deadline, kind, failed_connects) = match reconnect.as_ref() {
                    Some(state) => (state.deadline, state.kind, state.failed_connects),
                    None => continue,
                };
                if tokio::time::Instant::now() > deadline {
                    close_expired_recovery(&mut session, &mut view, kind);
                    reconnect = None;
                    session.dirty = true;
                    running = false;
                    continue;
                }
                // The connect leg (bounded connect + hello) runs OFF the
                // loop -- the select keeps polling UI input and rendering
                // while it is out; the reattach leg runs inline under its
                // own bound when it lands.
                let socket_path = options.socket_path.clone();
                let (attempt_tx, attempt_rx) = tokio::sync::oneshot::channel();
                reconnect_connect = Some(attempt_rx);
                reconnect_attempt_in_flight = true;
                // One bounded connect+hello per attempt (TS #2458: the
                // shutdown recovery's discovery waits no longer than the
                // bound); the loop's own cadence retries. After the first
                // failed connect of an unexpected loss, the attempt first
                // relaunches the daemon of this build, so the workers that
                // outlived the lost supervisor are adopted before their
                // lost-exit window ends.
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
                    // No outer timeout: dropping the future mid-attempt
                    // would cancel an in-flight handshake without its
                    // reader abort running (a leaked reader and socket on
                    // an accepting-but-silent daemon). The leg self-bounds
                    // -- the launcher waits a bounded startup, and the
                    // connect and hello carry their own budgets and abort
                    // their own reader on failure.
                    if let Some(launcher) = relaunch {
                        if let Err(error) = launcher.ensure().await {
                            let _ = attempt_tx.send(Err(error.context("relaunch the Eukhe daemon")));
                            return;
                        }
                    }
                    let _ = attempt_tx.send(DaemonClient::connect(&socket_path).await);
                });
            }
            maybe_attempt = async {
                match reconnect_connect.as_mut() {
                    Some(receiver) => receiver.await,
                    // Nothing in flight: park the arm -- the type is
                    // inferred from the in-flight arm, and the tick is the
                    // only spawner (a plain `None` return would hot-spin).
                    None => std::future::pending().await,
                }
            } => {
                reconnect_connect = None;
                reconnect_attempt_in_flight = false;
                // The deadline check runs here too: the tick arm parks
                // while an attempt is in flight, so the window can never
                // overrun its advertised bound by more than the in-flight
                // attempt's connect leg -- the expiry note fires as soon as
                // the leg reports back.
                let expired = match reconnect.as_ref() {
                    Some(state) => tokio::time::Instant::now() > state.deadline,
                    None => continue,
                };
                let kind = match reconnect.as_ref() {
                    Some(state) => state.kind,
                    None => continue,
                };
                if expired {
                    close_expired_recovery(&mut session, &mut view, kind);
                    reconnect = None;
                    session.dirty = true;
                    running = false;
                    continue;
                }
                match maybe_attempt {
                    Ok(Ok((client, fresh_events))) => {
                        // The reattach self-bounds (its budget is inside
                        // the function, so a timeout cannot cancel the
                        // failure-path client close); the budget's expiry
                        // is a RETRY outcome, never a fatal one (a queued
                        // attach can legitimately wait out a slow restore).
                        match session.reattach_after_recovery(client, &mut view).await {
                            Ok(crate::session_ui::ReattachOutcome::Attached) => {
                                events = fresh_events;
                                events_closed = false;
                                reader_dead = session.client.reader_dead();
                                // The fresh connection owes nothing to the
                                // old one's loss states: a retained
                                // supervisor-loss flag or a session-plane
                                // retry left over from before the reconnect
                                // must not fire on the new link.
                                supervisor_lost = false;
                                session_reconnect = None;
                                // Re-arm the loss watch for the fresh
                                // connection: the new client's supervisor
                                // reader can die later, and the one-shot
                                // latch must not park that loss.
                                reader_loss_handled = false;
                                reconnect = None;
                                session.dirty = true;
                            }
                            Ok(crate::session_ui::ReattachOutcome::AttachBudgetExceeded) => {
                                // The queued attach outlived the attempt's
                                // budget (a slow restore): schedule another
                                // on both paths (never a fatal exit).
                                session.note(
                                    "the daemon is still restoring -- retrying...",
                                    &mut view,
                                );
                                session.dirty = true;
                                if let Some(state) = reconnect.take() {
                                    reconnect = Some(state.next_attempt());
                                }
                            }
                            Err(error) => {
                                // An unexpected-loss reattach failure is a
                                // hiccup like any other (the worker still
                                // respawning), and a shutdown recovery
                                // retries until its own bound lands the
                                // saved-transcript close (TS #2458): keep
                                // retrying through the window instead of
                                // exiting -- the pane never dies to it (the
                                // operator's kicked-out class). The update
                                // path keeps its exit semantics.
                                if matches!(kind, RecoveryKind::Lost | RecoveryKind::Shutdown) {
                                    session.note_as(
                                        &format!("reattach failed: {error:#} -- retrying..."),
                                        crate::chat::StatusKind::Warning,
                                        &mut view,
                                    );
                                    session.dirty = true;
                                    if let Some(state) = reconnect.take() {
                                        reconnect = Some(state.next_attempt());
                                    }
                                } else {
                                    session.note(
                                        &format!("reattach after the update failed: {error:#} -- run `eukhe attach` to resume"),
                                        &mut view,
                                    );
                                    session.dirty = true;
                                    running = false;
                                }
                            }
                        }
                    }
                    Ok(Err(_)) => {
                        if let Some(mut state) = reconnect.take() {
                            state.failed_connects += 1;
                            reconnect = Some(state.next_attempt());
                        }
                    }
                    Err(_) => {
                        // The attempt leg was dropped (a superseded
                        // attempt): the next tick re-arms.
                    }
                }
            }
            _session_reconnect_tick = async {
                match session_reconnect.as_ref() {
                    Some(state) => tokio::time::sleep_until(state.next_attempt).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                if let Some(state) = session_reconnect.take() {
                    session_reconnect = retry_session_attach(&mut session, &mut view, state).await;
                }
            }
            () = async {
                // The quiet tick runs only while work is actually
                // pending: a parked editor autocomplete request (TS
                // resolves suggestions asynchronously after the
                // keystroke batch, so a typed command plus Enter in one
                // burst submits as typed and the dropdown opens only
                // once typing pauses) or a settle recheck. An idle
                // surface parks this arm -- TS keeps no free-running timer either
                // (the loader's interval runs only while a turn
                // animates, scheduleRender arms only on a render
                // request), so the unconditional tick spent its wakeups
                // on nothing observable.
                match quiet_tick_deadline {
                    Some(deadline) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            } => {
                quiet_tick_deadline = None;
                // A keystroke already queued when the tick fires comes
                // first: the loop can wake to both ready at once (a long
                // frame, a starved thread), and the select picks either
                // -- the key restarts the window exactly as the input
                // arm's receipt would have, so the parked request waits
                // for the rest of the burst instead of a mid-burst
                // dropdown taking its Enter.
                match ui_rx.try_recv() {
                    Ok(input) if matches!(input, UiInput::Key(_) | UiInput::Paste(_)) => {
                        pending.push_back(input);
                    }
                    Ok(input) => {
                        pending.push_back(input);
                        session.materialize_editor_autocomplete(&mut view);
                    }
                    Err(_) => session.materialize_editor_autocomplete(&mut view),
                }
            }
            () = async {
                // The 2s bash-activity poll, on its own absolute
                // deadline and only on daemons that advertise the
                // kernel-bash registry (the same gate the spawn applies --
                // without the capability every fire was a no-op, so the
                // arm parks and an idle surface spends no wakeups on it).
                if !bash_refresh_wanted {
                    std::future::pending::<()>().await;
                }
                tokio::time::sleep_until(
                    tokio::time::Instant::from_std(last_bash_refresh + Duration::from_secs(2)),
                )
                .await;
            } => {
                last_bash_refresh = Instant::now();
                session.spawn_bash_activity_refresh();
            }
            () = async {
                // The factory lane's 2s poll: the bash poll's cadence
                // and gate, armed on daemons that advertise the
                // factory lane. The poll runs whether or not the page
                // is open (the dock's factory count stays live); an
                // open page adds its selected run's watch ahead of the
                // graph inside the same serialized cycle.
                if !factory_refresh_wanted {
                    std::future::pending::<()>().await;
                }
                tokio::time::sleep_until(
                    tokio::time::Instant::from_std(last_factory_refresh + Duration::from_secs(2)),
                )
                .await;
            } => {
                last_factory_refresh = Instant::now();
                session.spawn_factory_refresh();
                session.spawn_workflow_refresh();
            }
            _frame = async {
                match render_deadline {
                    Some(deadline) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            } => {
                // The coalesced frame's deadline arrived: the render gate
                // below paints the accumulated state now.
            }
        }

        // The dock follows the clock: the loop's duration limit counts
        // down on every refresh; the row only repaints when it changes.
        session.sync_activity_dock(&mut view);

        // Spinner animation (TS `Loader`'s `setInterval(80ms)` drives the
        // phase, not the render rate): the frame gate below caps renders,
        // so a per-iteration increment would spin the loader too fast --
        // the phase follows the animating clock instead, and only a phase
        // change dirties the frame (TS's interval callback is the only
        // requestRender a quiet turn produces, so a turn without stream
        // events paints at the 80ms loader cadence, not the 16ms frame
        // cap).
        // Any loader animates: the send before the admission, the gap
        // between a run's requests, and a compaction outside a turn have
        // a loader up with no engine turn active. The pinned agents block
        // animates too: its spinners and durations tick while it shows.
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
            if phase != last_pulse_phase {
                session.dirty = true;
            }
            // Arm the next phase boundary: without a deadline the select
            // would only wake on the 50ms tick, adding up to a full tick
            // of spinner latency to every phase change.
            let next_phase = next_spinner_deadline(started, now);
            if render_deadline.is_none_or(|deadline| deadline > next_phase) {
                render_deadline = Some(next_phase);
            }
        } else {
            anim_started = None;
            last_pulse_phase = usize::MAX;
        }

        // The Ctrl+C exit hint expires on a timer (TS
        // `showCtrlCExitHint`'s setTimeout requestRender): once the
        // window passed, the hint row repaints away. The expiry's
        // wake arm lives in the pre-select inventory (see the frame-wake
        // comment there): the wake fires at the expiry, this check marks
        // the row dirty, and the same iteration's frame gate repaints
        // it away.
        if session.ctrl_c_hint_expiry().is_some() {
            hint_painted = true;
        } else if hint_painted {
            session.dirty = true;
            hint_painted = false;
        }

        // The action toasts auto-dismiss on their TTL: once one goes, the
        // overlay repaints away (the same tick-driven repaint the exit
        // hint's expiry uses).
        if view.toasts.prune_expired(Instant::now()) {
            session.dirty = true;
        }

        // The tray override row (the Ctrl+C exit hint, or the streaming
        // follow-up hint over a draft) follows the session's hint state on
        // every frame. Refreshed here -- after the select, right before
        // the paint -- because a loop-top refresh goes stale across the
        // select's sleep: the expiry-deadline wake would repaint the hint
        // with the pre-sleep value and the corrected tray would never get
        // another paint.
        view.chrome.tray_override = session.tray_override(&view);
        status.sync(&session, &view)?;

        // The frame gate (TS `scheduleRender`: at most one render per
        // MIN_RENDER_INTERVAL_MS): every state change inside the window
        // coalesces into the next frame -- a stream burst renders at most
        // one frame per tick instead of one full-transcript layout per
        // event, an idle session re-renders nothing, and a dirty state
        // inside the window waits for the deadline arm above instead of
        // burning a render now.
        if session.dirty {
            // Headless capture renders every change unless its plan asked
            // for the gate ([`HeadlessStep::FrameGate`]): the per-change
            // frame sequence is what most verifiers assert on.
            let interval_elapsed = !renderer.frame_gated()
                || last_render_at.is_none_or(|at| at.elapsed() >= MIN_RENDER_INTERVAL);
            if interval_elapsed {
                if renderer.is_terminal() {
                    renderer.draw(&mut view)?;
                } else {
                    // The paint bookkeeping matches the terminal's: a
                    // paint satisfied the armed deadline, and the
                    // pre-select inventory re-arms every wake still
                    // pending, so the harness runs the terminal's wake
                    // path.
                    renderer.render_headless(&mut session, &mut view);
                }
                session.dirty = false;
                last_render_at = Some(Instant::now());
                last_pulse_phase = view.pulse_frame;
                render_deadline = None;
            } else {
                render_deadline = Some(last_render_at.unwrap() + MIN_RENDER_INTERVAL);
            }
        } else if render_deadline.is_some_and(|deadline| deadline <= Instant::now()) {
            // A fired deadline with nothing dirty to paint must not
            // re-fire on every iteration (the sleep is in the past, so
            // the arm would return immediately): drop it. A future arm
            // (the spinner's next phase boundary) stays: the select needs
            // that wakeup even when nothing else is dirty.
            render_deadline = None;
        }
        if session.exit_requested {
            running = false;
        }
    }

    // The run decided to leave: arm the force-quit deadline so every
    // cleanup step below is best-effort (stats fetch, detach). A wedged
    // shutdown path cannot hold the process
    // open past it; the healthy path always finishes well inside.
    // A handoff (agents-back, a `/resume` selection) is a view switch,
    // not an exit: the process keeps running, and TS `returnToAgentsView`
    // has no exit deadline -- its `teardownSessionUi` drain may take its
    // full second while the app simply waits. Arming here turned a busy
    // box's slow switch into a mid-teardown process kill ("shutdown
    // stalled; forced exit.", the live report), so the deadline covers
    // only the leaves that end this process.
    let handing_off = session.open_agents_view || session.pending_selection.is_some();
    let status_reports = status.leave(if handing_off {
        crate::terminal_status::Leave::Handoff
    } else {
        crate::terminal_status::Leave::Process {
            last_run: session.last_run_end(),
        }
    })?;
    if renderer.is_terminal() && !handing_off {
        exit_guard.arm_for_exit();
    }
    // TS `returnToAgentsView` -> `stashDraftForAgentsView` + the
    // `teardownSessionUi` release: a handoff to the agents view (or a
    // `/resume <selector>` chain -- this build's switch surfaces) stashes
    // the live draft for the session being left; every exit releases the
    // run's binding (a held draft stays in the store for the next view).
    if session.open_agents_view || session.pending_selection.is_some() {
        session.stash_draft_for_agents_view(&view);
    }
    session.release_prompt_stash_session();
    // TS `shutdown` fetches the session stats while the connection is
    // alive, then prints the resume hint after teardown; eukhe-cli prints it
    // once the terminal is restored. Bounded best-effort. A handoff (the
    // agents view, a `/resume <selector>` switch) never prints it (TS
    // `returnToAgentsView` skips the stats fetch entirely -- the next
    // surface is another view, not a process exit), so the round-trip is
    // dead work on that path.
    // `/restart` starts this session again at once: no hint either.
    let resume_hint = if handing_off || session.restart_target.is_some() {
        None
    } else {
        session.exit_resume_hint(&view.theme).await
    };
    // Detach explicitly so the session's attached-client count stays honest;
    // the supervisor also detaches this connection when the socket closes.
    // Bounded hard: a wedged worker socket can never hold the exit path.
    // The agents-view handoff fires the detach in the background instead
    // (attached-client bookkeeping must not delay the switch; the request
    // is on the wire before the handoff returns, and the background task
    // owns this connection until the daemon answers or the cap fires).
    if session.open_agents_view {
        session.detach_for_handoff();
    } else {
        session.detach_for_exit().await;
    }
    // Agents-back, `/resume`, and `/resume <selector>` hand the terminal to
    // the next surface in-process: the live area clears for it. Every
    // other exit leaves the live area as the final output.
    let surface_exit = if session.open_agents_view || session.pending_selection.is_some() {
        SurfaceExit::Handoff
    } else {
        SurfaceExit::Process
    };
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
    // A handoff (agents view, `/resume <selector>`) lets the process keep
    // running, and `/restart` replaces it: retire the watchdog. Every
    // other completion is a process exit, where the deadline dies with the
    // process -- or fires when the exit wedged, which is the point.
    if outcome.return_to_agents_view
        || outcome.selection_request.is_some()
        || outcome.restart.is_some()
    {
        exit_guard.cancel();
    }
    Ok(outcome)
}
