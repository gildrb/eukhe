use super::*;

#[test]
fn a_refused_parent_registration_keeps_the_children_running() {
  match parent_registration(Err(HeadlessParentError::Refused("unknown command".into()))) {
    Ok(None) => {}
    Ok(Some(_)) => panic!("a refused registration must not yield a link"),
    Err(error) => panic!("a refusal is compatibility, not an error: {error:#}"),
  }
}

#[test]
fn a_timed_out_or_link_failed_parent_registration_surfaces_the_error() {
  let Err(timed_out) = parent_registration(Err(HeadlessParentError::TimedOut)) else {
    panic!("a timeout must surface an error");
  };
  assert!(timed_out.to_string().contains("did not answer"));
  let Err(link) = parent_registration(Err(HeadlessParentError::Link(anyhow::anyhow!(
    "socket closed"
  )))) else {
    panic!("a link failure must surface an error");
  };
  assert!(link.to_string().contains("socket closed"));
}
