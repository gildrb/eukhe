use super::{after_key, PaneKey};
use crate::agents::worker_pane::PaneMode;

#[test]
fn pane_keys_move_between_hidden_docked_and_full() {
  let modes = [PaneMode::Hidden, PaneMode::Docked, PaneMode::Full];
  assert_eq!(
    modes.map(|mode| (
      after_key(mode, PaneKey::Toggle),
      after_key(mode, PaneKey::Full)
    )),
    [
      (PaneMode::Docked, PaneMode::Full),
      (PaneMode::Hidden, PaneMode::Full),
      (PaneMode::Hidden, PaneMode::Docked),
    ]
  );
}
