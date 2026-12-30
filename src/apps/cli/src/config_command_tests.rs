use super::*;

#[test]
fn selector_rows_preserve_group_hierarchy() {
  use eukhe_core::resources::packages::{
    MetadataSource, PathMetadata, ResourceOrigin, ResourceType,
  };
  let item = resource_config::ResourceItem {
    path: PathBuf::from("/agent/skills/my-skill/SKILL.md"),
    enabled: true,
    metadata: PathMetadata {
      source: MetadataSource::Auto,
      scope: eukhe_core::resources::packages::SourceScope::User,
      origin: ResourceOrigin::TopLevel,
      base_dir: None,
    },
    resource_type: ResourceType::Skills,
    display_name: "my-skill".to_string(),
    group_key: String::new(),
    subgroup_key: String::new(),
  };
  let group = resource_config::ResourceGroup {
    key: "g".to_string(),
    label: "User (~/.eukhe/)".to_string(),
    scope: eukhe_core::resources::packages::SourceScope::User,
    origin: ResourceOrigin::TopLevel,
    source: MetadataSource::Auto,
    subgroups: vec![resource_config::ResourceSubgroup {
      resource_type: ResourceType::Skills,
      label: "Skills",
      items: vec![item],
    }],
  };
  let (rows, items) = selector_rows(&[group]);
  assert_eq!(rows.len(), 3);
  assert!(matches!(&rows[0], SelectorRow::Group(label) if label == "User (~/.eukhe/)"));
  assert!(matches!(&rows[1], SelectorRow::Subgroup(label) if label == "Skills"));
  match &rows[2] {
    SelectorRow::Item {
      key,
      label,
      checked,
      ..
    } => {
      assert_eq!(key, "0");
      assert_eq!(label, "my-skill");
      assert!(*checked);
    }
    other => panic!("expected an item row, got {other:?}"),
  }
  assert_eq!(items.len(), 1);
}
