use super::*;
use crate::preferences::client_settings::LocalRoleModel;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

/// Every role, then the all-roles row.
fn rows() -> Vec<RoleRow> {
  ModelRole::ALL
    .into_iter()
    .map(HubTarget::Role)
    .chain([HubTarget::AllRoles])
    .map(|target| RoleRow {
      target,
      value: format!("p/{}", target.id()),
      source: "global",
      set: true,
    })
    .collect()
}

/// A role's own setting is set; a role on the all-roles model shows
/// that model under `all roles`, not as its own; an unset one its
/// fallback.
#[test]
fn a_row_names_where_its_model_comes_from() {
  let value = |selector: Option<&str>, source| ModelRoleValue {
    selector: selector.map(str::to_owned),
    source,
    fallback: "the session model".to_owned(),
    thinking: None,
  };
  let memory = HubTarget::Role(ModelRole::Memory);
  assert_eq!(
    [
      RoleRow::from_value(memory, &value(Some("p/own"), ModelRoleSource::Project)),
      RoleRow::from_value(memory, &value(Some("p/all"), ModelRoleSource::AllRoles)),
      RoleRow::from_value(memory, &value(None, ModelRoleSource::Unset)),
      RoleRow::from_value(
        HubTarget::AllRoles,
        &value(Some("p/all"), ModelRoleSource::Global)
      ),
    ],
    [
      RoleRow {
        target: memory,
        value: "p/own".to_owned(),
        source: "project",
        set: true,
      },
      RoleRow {
        target: memory,
        value: "p/all".to_owned(),
        source: "all roles",
        set: false,
      },
      RoleRow {
        target: memory,
        value: "auto: the session model".to_owned(),
        source: "default",
        set: false,
      },
      RoleRow {
        target: HubTarget::AllRoles,
        value: "p/all".to_owned(),
        source: "global",
        set: true,
      },
    ]
  );
}

#[test]
fn enter_chooses_backspace_and_x_clear_esc_closes() {
  let mut hub = ModelHub::new(rows(), 30);
  let memory = HubTarget::Role(ModelRole::Memory);
  assert_eq!(hub.handle_key("down", &kb()), ModelHubAction::None);
  assert_eq!(
    hub.handle_key("enter", &kb()),
    ModelHubAction::Choose(memory)
  );
  assert_eq!(
    hub.handle_key("backspace", &kb()),
    ModelHubAction::Clear(memory)
  );
  assert_eq!(hub.handle_key("x", &kb()), ModelHubAction::Clear(memory));
  // Up from the first row wraps to the all-roles row, the last.
  assert_eq!(hub.handle_key("up", &kb()), ModelHubAction::None);
  assert_eq!(hub.handle_key("up", &kb()), ModelHubAction::None);
  assert_eq!(
    hub.handle_key("enter", &kb()),
    ModelHubAction::Choose(HubTarget::AllRoles)
  );
  assert_eq!(hub.handle_key("escape", &kb()), ModelHubAction::Close);
}

#[test]
fn typing_searches_the_roles_and_esc_clears_the_search_first() {
  let mut hub = ModelHub::new(rows(), 30);
  for key in ["d", "i", "c"] {
    hub.handle_key(key, &kb());
  }
  assert_eq!(
    hub.selected_target(),
    Some(HubTarget::Role(ModelRole::Dictation))
  );
  // With a search typed, Backspace edits it instead of clearing.
  assert_eq!(hub.handle_key("backspace", &kb()), ModelHubAction::None);
  assert_eq!(hub.handle_key("escape", &kb()), ModelHubAction::None);
  assert_eq!(
    hub.selected_target(),
    Some(HubTarget::Role(ModelRole::Chat))
  );
  assert_eq!(hub.handle_key("escape", &kb()), ModelHubAction::Close);
}

#[test]
fn a_local_choice_assigns_its_selector_and_esc_goes_back() {
  let choices = LocalRoleChoices {
    models: vec![LocalRoleModel {
      id: "lfm2.5-230m".to_owned(),
      title: "LFM2.5 230M".to_owned(),
      installed: false,
    }],
    takes_remote: true,
  };
  let items = local_choice_items(&choices, &[("prov".to_owned(), "m1".to_owned())]);
  assert_eq!(items[0].detail, "LFM2.5 230M (not installed)");
  let titles = HubTarget::Role(ModelRole::Titles);
  let mut hub = ModelHub::new(rows(), 30);
  hub.open_choices(ModelRole::Titles, items, Some("prov/m1"));
  assert_eq!(hub.step_target(), Some(titles));
  assert_eq!(
    hub.handle_key("enter", &kb()),
    ModelHubAction::Assign {
      target: titles,
      selection: ModelSelectionApplied {
        provider: "prov".to_owned(),
        model_id: "m1".to_owned(),
        effort: None,
      },
    }
  );
  assert_eq!(hub.handle_key("escape", &kb()), ModelHubAction::None);
  assert_eq!(hub.step_target(), None);
  assert_eq!(hub.selected_target(), Some(titles));
}

#[test]
fn a_late_remote_catalog_keeps_the_local_role_search_and_selection() {
  let choices = LocalRoleChoices {
    models: Vec::new(),
    takes_remote: true,
  };
  let model = |id: &str| ("prov".to_owned(), id.to_owned());
  let mut hub = ModelHub::new(rows(), 30);
  hub.open_choices(ModelRole::Titles, local_choice_items(&choices, &[]), None);
  hub.paste("moon");
  hub.open_choices(
    ModelRole::Titles,
    local_choice_items(&choices, &[model("sun"), model("moon")]),
    None,
  );
  assert_eq!(
    hub.handle_key("enter", &kb()),
    ModelHubAction::Assign {
      target: HubTarget::Role(ModelRole::Titles),
      selection: ModelSelectionApplied {
        provider: "prov".to_owned(),
        model_id: "moon".to_owned(),
        effort: None,
      },
    }
  );
}

#[test]
fn a_speech_role_lists_only_its_local_models() {
  let choices = LocalRoleChoices {
    models: vec![LocalRoleModel {
      id: "kokoro".to_owned(),
      title: "Kokoro".to_owned(),
      installed: true,
    }],
    takes_remote: false,
  };
  let items = local_choice_items(&choices, &[("prov".to_owned(), "m1".to_owned())]);
  assert_eq!(
    items.iter().map(ChoiceItem::selector).collect::<Vec<_>>(),
    ["local/kokoro"]
  );
}

#[test]
fn a_catalog_replacement_reindexes_search_and_preserves_a_nested_selected_id() {
  let choices = LocalRoleChoices {
    models: Vec::new(),
    takes_remote: true,
  };
  let items =
    |ids: [&str; 2]| local_choice_items(&choices, &ids.map(|id| ("p".to_owned(), id.to_owned())));
  let mut hub = ModelHub::new(rows(), 30);
  hub.open_choices(
    ModelRole::Titles,
    items(["alpha", "alt/a"]),
    Some("p/alt/a"),
  );
  hub.paste("a");
  hub.open_choices(ModelRole::Titles, items(["alt/a", "azure"]), None);
  let selected = |id: &str| ModelHubAction::EditFallback {
    role: ModelRole::Titles,
    selector: Some(format!("p/{id}")),
  };
  assert_eq!(hub.handle_key("ctrl+f", &kb()), selected("alt/a"));
  hub.handle_key("z", &kb());
  assert_eq!(hub.handle_key("ctrl+f", &kb()), selected("azure"));
}
