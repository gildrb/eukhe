use super::*;
use crate::status::incident_notices::{
  dismiss_incident_notice_state, IncidentNotice, IncidentNoticeKind,
};

fn notice(time_ms: i64) -> IncidentNotice {
  IncidentNotice {
    kind: IncidentNoticeKind::WorkerCrash,
    key: "worker-crash|worker test".to_string(),
    severity: eukhe_types::incident::IncidentSeverity::Error,
    subject: "worker test".to_string(),
    time_ms,
    text: format!("worker test crashed at {time_ms}"),
  }
}

#[tokio::test]
async fn a_background_poll_never_resurrects_a_notice_dismissed_in_flight() {
  let mut mode = mode_with_parent_and_child();
  mode.incident_notice_state.notice = Some(notice(10));
  let mut in_flight = mode.incident_notice_state.clone();
  in_flight.log_offset = Some(42);
  mode.incident_refreshing = true;
  assert!(dismiss_incident_notice_state(
    &mut mode.incident_notice_state
  ));
  assert!(
    mode.apply_incident_refresh(Ok(Box::new(in_flight))),
    "a concurrent dismissal requests re-derivation off the input loop"
  );
  assert!(mode.incident_notice_state.notice.is_none());
  assert_eq!(
    mode.incident_notice_state.log_offset,
    Some(42),
    "re-derivation must not reread consumed log bytes"
  );
  let mut rederived = mode.incident_notice_state.clone();
  rederived.notice = Some(notice(20));
  assert!(!mode.apply_incident_refresh(Ok(Box::new(rederived))));
  assert_eq!(
    mode
      .incident_notice_state
      .notice
      .as_ref()
      .map(|notice| notice.time_ms),
    Some(20),
    "a genuinely newer crash still surfaces"
  );
}

#[tokio::test]
async fn incident_poll_loading_and_failure_leave_navigation_available() {
  let mut mode = mode_with_parent_and_child();
  mode.incident_refreshing = true;
  let header = mode
    .render_incident_notice(120)
    .iter()
    .map(flat)
    .collect::<Vec<_>>()
    .join("\n");
  assert!(header.contains("Checking daemon incidents"));
  let selected = mode.selected;
  mode.handle_key("down");
  assert_ne!(mode.selected, selected, "loading must not hold list input");
  assert!(!mode.apply_incident_refresh(Err("read denied".to_string())));
  let header = mode
    .render_incident_notice(120)
    .iter()
    .map(flat)
    .collect::<Vec<_>>()
    .join("\n");
  assert!(header.contains("Incident log unavailable: read denied"));
  assert!(!header.contains("Checking daemon incidents"));
  let mut recovered = mode.incident_notice_state.clone();
  recovered.read_error = None;
  assert!(!mode.apply_incident_refresh(Ok(Box::new(recovered))));
  assert_eq!(mode.render_incident_notice(120), Vec::<Line>::new());
}
