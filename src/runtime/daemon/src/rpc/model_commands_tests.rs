use super::*;
use crate::rpc::error::THINKING_LEVELS;

#[test]
fn thinking_level_settings_share_the_wire_names() {
  for name in THINKING_LEVELS {
    let level: eukhe_core::resources::settings::ThinkingLevelSetting =
      ModelThinkingLevel::parse(name).unwrap();
    assert_eq!(serde_json::to_value(level).unwrap(), json!(name));
  }
}
