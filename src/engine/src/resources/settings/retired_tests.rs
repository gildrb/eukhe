use super::*;
use crate::resources::settings::InMemorySettingsStorage;

const TELEMETRY: RetiredSetting = RetiredSetting {
  scope: SettingsScope::Global,
  id: "telemetry",
};
const CHANNEL: RetiredSetting = RetiredSetting {
  scope: SettingsScope::Project,
  id: "updateChannel",
};

/// A retired setting is named until a session names it; one saved out
/// of its file stays to name until then.
#[test]
fn each_retired_setting_is_named_once() {
  let storage = InMemorySettingsStorage::default();
  let first = unnamed(&storage, &[TELEMETRY]);
  note_pending(&storage, &[CHANNEL]);
  let with_pending = unnamed(&storage, &[TELEMETRY]);
  note_named(&storage, &[TELEMETRY, CHANNEL]);
  note_pending(&storage, &[TELEMETRY]);
  let after = unnamed(&storage, &[TELEMETRY]);
  assert_eq!(
    (first, with_pending, after),
    (vec![TELEMETRY], vec![TELEMETRY, CHANNEL], Vec::new())
  );
}
