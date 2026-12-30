use super::{
  mpsc, AgentView, ExitGuard, InteractiveOutcome, Renderer, Result, SessionSelection, SurfaceExit,
  UiInput,
};
use crate::render::glyphs::WARN;
use crate::transcript::chat::{ChatEntry, StatusKind};

pub(super) enum OpenFailure {
  Connect(anyhow::Error),
  Open(anyhow::Error),
}

/// # Errors
pub(super) async fn finish_failed_connect(
  error: anyhow::Error,
  exit_guard: &ExitGuard,
  mut renderer: Renderer,
  view: &mut AgentView,
  ui_rx: &mut mpsc::UnboundedReceiver<UiInput>,
) -> Result<InteractiveOutcome> {
  if renderer.is_terminal() {
    while ui_rx.try_recv().is_ok() {}
    view.push_entry(ChatEntry::Status {
      text: format!("{WARN} Error: {error:#}"),
      kind: StatusKind::Error,
    });
    view.push_entry(ChatEntry::Status {
      text: "Press any key to exit.".to_string(),
      kind: StatusKind::Info,
    });
    renderer.draw(view)?;
    while let Some(input) = ui_rx.recv().await {
      match input {
        UiInput::Key(_) => break,
        UiInput::Resize => {
          super::render::resize_view(view);
          renderer.draw(view)?;
        }
        UiInput::Paste(_)
        | UiInput::Submit(_)
        | UiInput::SubmitAndSettle { .. }
        | UiInput::SettleIdle
        | UiInput::Wait { .. }
        | UiInput::Scroll(_)
        | UiInput::Mouse(_)
        | UiInput::HeadlessDone => {}
      }
    }
    exit_guard.arm_for_exit();
  }
  renderer.finish(SurfaceExit::Process, view);
  Err(error)
}

/// # Errors
pub(super) fn finish_failed_open(
  error: anyhow::Error,
  selection: &SessionSelection,
  exit_guard: &ExitGuard,
  renderer: Renderer,
  view: &AgentView,
) -> Result<InteractiveOutcome> {
  let unknown_session = match selection {
    SessionSelection::Attach(selector) => {
      let expected = format!("Unknown active session: {selector}");
      error
        .chain()
        .any(|cause| {
          cause
            .downcast_ref::<eukhe_client::daemon_client::RequestRejected>()
            .is_some_and(|rejection| rejection.message == expected)
        })
        .then(|| format!("Session {selector} is no longer running -- pick a session to continue."))
    }
    SessionSelection::New | SessionSelection::NewChild { .. } | SessionSelection::Resume(_) => None,
  };
  let notice = unknown_session.or_else(|| {
    if eukhe_client::daemon_client::is_daemon_timeout(&error) {
      Some(format!("{error:#} -- pick a session to continue."))
    } else if eukhe_client::daemon_client::is_daemon_rejection(&error) {
      Some(format!("{error:#}"))
    } else {
      None
    }
  });
  let Some(notice) = notice else {
    if renderer.is_terminal() {
      exit_guard.arm_for_exit();
    }
    renderer.finish(SurfaceExit::Process, view);
    return Err(error);
  };
  exit_guard.cancel();
  let frames = renderer.finish(SurfaceExit::Handoff, view);
  Ok(InteractiveOutcome {
    return_to_agents_view: true,
    agents_view_notice: Some(notice),
    frames,
    ..Default::default()
  })
}
