use super::*;
use crate::input::keybindings::{KeybindingsManager, HOST_ALT_LABEL};
use crate::preferences::theme::{ColorMode, Theme};
use eukhe_types::JsNumber;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn model(
  provider: &str,
  id: &str,
  name: &str,
  reasoning: bool,
  levels: Option<&[&str]>,
) -> CatalogModel {
  serde_json::from_value(serde_json::json!({
      "id": id, "name": name, "api": "openai-completions", "provider": provider,
      "baseUrl": "https://example.invalid/v1", "reasoning": reasoning,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000, "maxTokens": 4096,
      "thinkingLevels": levels.unwrap_or(&["off"]),
      "serviceTiers": ["default"],
  }))
  .expect("mock model deserializes")
}

fn with_metrics(mut entry: CatalogModel, int: Option<f64>, tps: Option<f64>) -> CatalogModel {
  entry.model.int = int.map(JsNumber::from);
  entry.model.tps = tps.map(JsNumber::from);
  entry
}

fn fable_levels() -> &'static [&'static str] {
  &["low", "medium", "high", "xhigh", "max"]
}

fn high_only_levels() -> &'static [&'static str] {
  &["off", "high"]
}

fn opus_levels() -> &'static [&'static str] {
  &["off", "low", "medium", "high", "max"]
}

fn battery_catalog() -> Vec<CatalogModel> {
  vec![
    model("local-inference", "mock-1", "Mock 1", false, None),
    model(
      "local-inference",
      "anthropic/claude-fable-5",
      "Claude Fable 5",
      true,
      Some(fable_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-haiku-4.5",
      "Claude Haiku 4.5",
      true,
      Some(high_only_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4.6",
      "Claude Opus 4.6",
      true,
      Some(opus_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4.7",
      "Claude Opus 4.7",
      true,
      Some(opus_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4.8",
      "Claude Opus 4.8",
      true,
      Some(opus_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-sonnet-4.5",
      "Claude Sonnet 4.5",
      true,
      Some(high_only_levels()),
    ),
    model(
      "local-inference",
      "anthropic/claude-sonnet-4.6",
      "Claude Sonnet 4.6",
      true,
      Some(opus_levels()),
    ),
    model(
      "local-inference",
      "deepseek/deepseek-v4",
      "Deepseek V4",
      false,
      None,
    ),
  ]
}

fn current() -> CurrentModel {
  CurrentModel {
    provider: "local-inference".to_string(),
    model_id: "mock-1".to_string(),
  }
}

fn configured() -> HashSet<String> {
  ["local-inference".to_string()].into_iter().collect()
}

fn picker_options(catalog: Vec<CatalogModel>) -> ModelPickerOptions {
  ModelPickerOptions {
    models: catalog,
    current: Some(current()),
    configured_providers: configured(),
    recent_models: Vec::new(),
    scoped_models: Vec::new(),
    thinking_level: Some(ModelThinkingLevel::Medium),
    viewport_rows: 19,
  }
}

fn frame_text(picker: &mut ModelPicker) -> Vec<String> {
  frame_text_at(picker, 120)
}

fn frame_text_at(picker: &mut ModelPicker, width: usize) -> Vec<String> {
  picker
    .render(&theme(), width, &kb())
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .map(|row| row.trim_end().to_string())
    .collect()
}

#[test]
fn scope_toggles_between_the_scoped_list_and_the_catalog() {
  let catalog = battery_catalog();
  let mut options = picker_options(catalog);
  options.scoped_models = [0, 3]
    .into_iter()
    .map(|index| {
      let entry = &options.models[index];
      ModelPicker::model_key_provider(&entry.model.provider, &entry.model.id)
    })
    .collect();
  let mut picker = ModelPicker::new(options);
  assert_eq!(
    picker.filtered_len(),
    2,
    "the picker opens on the scoped list"
  );
  let rows = frame_text(&mut picker);
  // TS v0.9.7 (the parity run's b3 frame): the scope row renders ABOVE
  // the search field with one leading space.
  let scope_row = rows
    .iter()
    .position(|row| row.starts_with(" Scope: all | scoped"));
  let search_row = rows
    .iter()
    .position(|row| row.contains("Search models"))
    .expect("the search field renders");
  assert!(
    scope_row.is_some_and(|scope_row| {
      scope_row < search_row
        && rows[scope_row].contains(&format!("{HOST_ALT_LABEL}+S scope (all/scoped)"))
    }),
    "the scope row renders above the search field with its leading space:
{}",
    rows.join("\n")
  );
  assert_eq!(picker.handle_key("alt+s", &kb()), ModelPickerAction::None);
  assert!(!picker.scoped_side(), "alt+s swaps to the catalog side");
  assert_eq!(
    picker.filtered_len(),
    9,
    "the catalog side lists everything"
  );
  assert_eq!(picker.handle_key("alt+s", &kb()), ModelPickerAction::None);
  assert!(picker.scoped_side(), "alt+s swaps back to the scoped side");
  assert_eq!(picker.filtered_len(), 2);
  assert_eq!(picker.handle_key("\u{df}", &kb()), ModelPickerAction::None);
  assert!(
    !picker.scoped_side(),
    "the option-composed \u{df} toggles too"
  );
  assert_eq!(picker.filtered_len(), 9);
}

#[test]
fn a_scope_the_catalog_cannot_resolve_still_scopes() {
  let catalog = battery_catalog();
  let mut options = picker_options(catalog);
  options.scoped_models = vec!["local-inference/mock-9".to_string()];
  let mut picker = ModelPicker::new(options);
  assert!(picker.has_scoped_models(), "the session's scope counts");
  assert_eq!(picker.filtered_len(), 0, "the scoped side has no rows yet");
  assert_eq!(picker.handle_key("alt+s", &kb()), ModelPickerAction::None);
  assert!(!picker.scoped_side(), "alt+s still offers the catalog side");
  assert_eq!(
    picker.filtered_len(),
    9,
    "the catalog side lists everything"
  );
  assert_eq!(picker.handle_key("alt+s", &kb()), ModelPickerAction::None);
  assert!(picker.scoped_side(), "alt+s returns to the scoped side");
  let mut refreshed = battery_catalog();
  refreshed.push(model("local-inference", "mock-9", "Mock 9", false, None));
  picker.update_state(None, refreshed, configured());
  assert_eq!(
    picker.filtered_len(),
    1,
    "the refresh resolved the key: the scoped row appears"
  );
}

#[test]
fn scope_resolution_preserves_order_and_first_duplicate_key() {
  let catalog = vec![
    model("local-inference", "same", "first", false, None),
    model("local-inference", "other", "other", false, None),
    model("local-inference", "same", "second", false, None),
  ];
  let mut options = picker_options(catalog);
  options.scoped_models = vec![
    "local-inference/same".to_string(),
    "local-inference/other".to_string(),
    "local-inference/same".to_string(),
    "local-inference/missing".to_string(),
  ];
  let picker = ModelPicker::new(options);
  let names: Vec<&str> = picker
    .scoped_positions
    .iter()
    .map(|&index| &*picker.all_models[index].name)
    .collect();
  assert_eq!(names, ["first", "other", "first"]);
}

#[test]
fn metric_formatting_matches_catalog_thresholds_and_absence() {
  let metric_rows = |int: Option<f64>, tps: Option<f64>| -> Vec<String> {
    let selected = with_metrics(
      model("local-inference", "metric-1", "Metric 1", false, None),
      int,
      tps,
    );
    let mut picker = ModelPicker::new(picker_options(vec![selected]));
    frame_text(&mut picker)
      .into_iter()
      .filter(|row| row.contains("Speed") || row.contains("IQ"))
      .collect()
  };
  assert_eq!(
    metric_rows(Some(19.4), Some(8.46)),
    [" Speed ~8.5 tok/s (catalog)", " IQ 19"]
  );
  assert_eq!(
    metric_rows(Some(19.4), Some(10.0)),
    [" Speed ~10 tok/s (catalog)", " IQ 19"]
  );
  assert_eq!(metric_rows(Some(36.5), None), [" IQ 37"]);
  assert_eq!(
    metric_rows(None, Some(254.2)),
    [" Speed ~254 tok/s (catalog)"]
  );
  assert_eq!(metric_rows(None, Some(0.0)), Vec::<String>::new());
  assert_eq!(metric_rows(Some(0.0), None), [" IQ 0"]);
  assert_eq!(
    metric_rows(Some(-1.0), Some(8.0)),
    [" Speed ~8.0 tok/s (catalog)"]
  );
  assert_eq!(metric_rows(None, Some(-1.0)), Vec::<String>::new());
  assert_eq!(
    metric_rows(Some(f64::NAN), Some(f64::INFINITY)),
    Vec::<String>::new()
  );
}

#[test]
fn the_current_model_leads_and_matches_only_by_provider_and_id() {
  let picker = ModelPicker::new(picker_options(battery_catalog()));
  let model = picker.selected_model().expect("selection");
  assert_eq!(&*model.id, "mock-1");
  assert_eq!(picker.selected, 0);
}

#[test]
fn enter_applies_the_selection() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "mock-1".to_string(),
      effort: None,
    }))
  );
}

#[test]
fn typed_filter_selects_the_match_and_enter_applies_it() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.set_query("haiku");
  assert_eq!(picker.query(), "haiku");
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "anthropic/claude-haiku-4.5".to_string(),
      effort: None,
    }))
  );
}

#[test]
fn set_query_prefill_leaves_the_caret_at_the_end() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.set_query("gp");
  assert_eq!(picker.search.cursor(), 2, "the caret sits after gp");
  picker.handle_key("t", &kb());
  assert_eq!(picker.query(), "gpt");
  assert_eq!(picker.search.cursor(), 3);
}

#[test]
fn typing_into_the_picker_filters_and_resets_the_selection() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  for character in "mock".chars() {
    assert_eq!(
      picker.handle_key(&character.to_string(), &kb()),
      ModelPickerAction::None
    );
  }
  assert_eq!(picker.query(), "mock");
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "mock-1".to_string(),
      effort: None,
    }))
  );
}

#[test]
fn escape_and_ctrl_c_cancel() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  assert_eq!(
    picker.handle_key("escape", &kb()),
    ModelPickerAction::Cancel
  );
  assert_eq!(
    picker.handle_key("ctrl+c", &kb()),
    ModelPickerAction::Cancel
  );
}

#[test]
fn navigation_wraps_and_enter_applies_the_moved_selection() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  assert_eq!(picker.handle_key("up", &kb()), ModelPickerAction::None);
  // Wrapped to the bottom of the list.
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "deepseek/deepseek-v4".to_string(),
      effort: None,
    }))
  );
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.handle_key("down", &kb());
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "anthropic/claude-fable-5".to_string(),
      effort: None,
    }))
  );
}

#[test]
fn arrows_on_a_single_effort_do_not_save_an_override() {
  for key in ["left", "right"] {
    let entry = model("local-inference", "single", "Single", true, Some(&["high"]));
    let mut picker = ModelPicker::new(picker_options(vec![entry]));
    picker.handle_key(key, &kb());
    assert_eq!(
      picker.handle_key("enter", &kb()),
      ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
        provider: "local-inference".to_owned(),
        model_id: "single".to_owned(),
        effort: None,
      }))
    );
  }
}

#[test]
fn left_right_adjust_the_selected_effort_and_enter_carries_it() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  // Move onto a reasoning model; its seeded effort is medium.
  picker.handle_key("down", &kb());
  // The empty filter keeps arrows on the effort cluster.
  assert_eq!(picker.handle_key("left", &kb()), ModelPickerAction::None);
  let selected = picker.row_at(picker.filtered[picker.selected]);
  assert_eq!(
    selected.effort.map(|(_, level)| level),
    Some(ModelThinkingLevel::Low)
  );
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "anthropic/claude-fable-5".to_string(),
      effort: Some("low".to_string()),
    }))
  );
}

#[test]
fn a_nonempty_filter_keeps_arrows_on_the_search_cursor() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  for character in "claude fable".chars() {
    picker.handle_key(&character.to_string(), &kb());
  }
  // The caret sits at the field's end: left moves the caret inside
  // the text, not the effort cluster or the picker.
  assert_eq!(picker.handle_key("left", &kb()), ModelPickerAction::None);
  assert_eq!(picker.query(), "claude fable");
  // Home walks the caret to the field's start; a further left acts
  // like Esc (TS `shouldTreatAsBack`: back only at column 0).
  assert_eq!(picker.handle_key("home", &kb()), ModelPickerAction::None);
  assert_eq!(picker.handle_key("left", &kb()), ModelPickerAction::Cancel);
}

#[test]
fn unconfigured_providers_mark_require_sign_in_and_sort_last() {
  let catalog = vec![
    model("local-inference", "mock-1", "Mock 1", false, None),
    model(
      "other",
      "unconfigured-model",
      "Unconfigured Model",
      false,
      None,
    ),
  ];
  let mut options = picker_options(catalog);
  options.current = None;
  let mut picker = ModelPicker::new(options);
  let rows = frame_text(&mut picker);
  // Configured providers first, unconfigured rows carry the sign-in
  // marking in their trailing cluster.
  assert!(rows
    .iter()
    .any(|row| row.contains("require sign in - other")));
  assert!(rows.iter().any(|row| row.contains("Mock 1")));
}

#[test]
fn models_missing_from_the_last_listing_are_not_marked_unavailable() {
  let offered = CatalogModel {
    account: AccountOffer::Offered,
    ..model("local-inference", "mock-1", "Mock 1", false, None)
  };
  let not_offered = CatalogModel {
    account: AccountOffer::NotOffered,
    ..model("local-inference", "mock-2", "Mock 2", false, None)
  };
  let not_refreshed = model("local-inference", "mock-3", "Mock 3", false, None);
  let mut options = picker_options(vec![offered, not_offered, not_refreshed]);
  options.current = None;
  let mut picker = ModelPicker::new(options);
  assert_eq!(
    [0, 1, 2].map(|index| picker.row_at(index).trailing),
    [
      vec![MenuSegment::muted("local-inference")],
      vec![
        MenuSegment::muted("not listed"),
        MenuSegment::muted("local-inference")
      ],
      vec![MenuSegment::muted("local-inference")],
    ]
  );
  let marked: Vec<bool> = ["Mock 1", "Mock 2", "Mock 3"]
    .iter()
    .map(|name| {
      frame_text(&mut picker)
        .iter()
        .any(|row| row.contains(name) && row.contains("not listed - local-inference"))
    })
    .collect();
  assert_eq!(marked, vec![false, true, false]);
}

#[test]
fn update_state_keeps_the_selection_on_the_surviving_model() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.handle_key("down", &kb());
  let mut catalog = battery_catalog();
  // The refresh drops one model and adds another.
  catalog.pop();
  catalog.push(model(
    "local-inference",
    "new/model",
    "New Model",
    false,
    None,
  ));
  picker.update_state(Some(current()), catalog, configured());
  let selected = picker.selected_model().expect("selection").clone();
  assert_eq!(&*selected.id, "anthropic/claude-fable-5");
}

#[test]
fn refresh_selects_the_current_scoped_row_when_the_selection_disappears() {
  let catalog = || {
    vec![
      model("local-inference", "mock-1", "Mock 1", false, None),
      model("local-inference", "mock-2", "Mock 2", false, None),
    ]
  };
  let mut options = picker_options(catalog());
  options
    .models
    .push(model("local-inference", "mock-3", "Mock 3", false, None));
  options.scoped_models = vec![
    "local-inference/mock-2".to_string(),
    "local-inference/mock-1".to_string(),
    "local-inference/mock-3".to_string(),
  ];
  let mut picker = ModelPicker::new(options);
  picker.handle_key("down", &kb());
  assert_eq!(picker.selected_model().map(|m| &*m.id), Some("mock-3"));

  picker.update_state(Some(current()), catalog(), configured());
  assert_eq!(picker.selected_model().map(|m| &*m.id), Some("mock-1"));
}

#[test]
fn a_refresh_drops_effort_the_selected_model_no_longer_offers() {
  let catalog = |levels: &[&str]| {
    vec![model(
      "local-inference",
      "mock-1",
      "Mock 1",
      true,
      Some(levels),
    )]
  };
  let mut picker = ModelPicker::new(picker_options(catalog(&["low", "high"])));
  assert!(picker.adjust_effort(CycleDirection::Forward));
  let ModelPickerAction::Apply(before) = picker.confirm() else {
    panic!("expected selection");
  };
  assert!(before.effort.is_some());
  picker.update_state(None, catalog(&["off"]), configured());
  let ModelPickerAction::Apply(after) = picker.confirm() else {
    panic!("expected selection");
  };
  assert_eq!(after.effort, None);
}

#[test]
fn the_effort_seed_clamps_to_the_model_levels() {
  let catalog = vec![
    model("local-inference", "mock-1", "Mock 1", false, None),
    model(
      "local-inference",
      "anthropic/claude-haiku-4.5",
      "Claude Haiku 4.5",
      true,
      Some(high_only_levels()),
    ),
  ];
  let picker = ModelPicker::new(picker_options(catalog));
  let haiku = picker.row_at(1);
  // Medium clamps up to the only supported level.
  assert_eq!(
    haiku.effort.map(|(_, level)| level),
    Some(ModelThinkingLevel::High)
  );
}

#[test]
fn the_effort_seed_takes_the_next_lower_served_level_without_a_higher_one() {
  let catalog = vec![model(
    "local-inference",
    "anthropic/claude-haiku-4.5",
    "Claude Haiku 4.5",
    true,
    Some(high_only_levels()),
  )];
  let mut options = picker_options(catalog);
  options.thinking_level = Some(ModelThinkingLevel::Max);
  let picker = ModelPicker::new(options);
  let haiku = picker.row_at(0);
  assert_eq!(
    haiku.effort.map(|(_, level)| level),
    Some(ModelThinkingLevel::High)
  );
}

#[test]
fn paging_moves_by_the_visible_window() {
  let mut catalog = battery_catalog();
  for extra in 0..20 {
    catalog.push(model(
      "local-inference",
      &format!("extra/{extra}"),
      "Extra",
      false,
      None,
    ));
  }
  let mut options = picker_options(catalog);
  options.current = None;
  let mut picker = ModelPicker::new(options);
  assert_eq!(
    picker.handle_key("pageDown", &kb()),
    ModelPickerAction::None
  );
  assert_eq!(picker.selected, picker.visible_items());
}

#[test]
fn the_sorted_order_matches_the_ts_chain() {
  let catalog = vec![
    model("other", "b-model", "B", false, None),
    model("local-inference", "z-model-2", "Z2", false, None),
    model("local-inference", "z-model-10", "Z10", false, None),
    model("local-inference", "mock-1", "Mock 1", false, None),
  ];
  let mut options = picker_options(catalog);
  options.current = Some(current());
  let picker = ModelPicker::new(options);
  let ids: Vec<&str> = picker.all_models.iter().map(|model| &*model.id).collect();
  assert_eq!(ids, vec!["mock-1", "z-model-2", "z-model-10", "b-model",]);
}

#[test]
fn an_empty_catalog_opens_the_empty_panel() {
  // TS `handleModelCommand` opens the menu regardless: an empty
  // catalog renders the bordered field and the no-match row.
  let mut picker = ModelPicker::new(picker_options(Vec::new()));
  let rows = frame_text(&mut picker);
  assert_eq!(rows[1], " >  Search models");
  assert!(rows.iter().any(|row| row == "  No matching models"));
}

#[test]
fn paste_edits_the_filter_like_the_ts_input() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.paste("mock-1");
  assert_eq!(picker.query(), "mock-1");
  assert_eq!(
    picker.handle_key("enter", &kb()),
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: "local-inference".to_string(),
      model_id: "mock-1".to_string(),
      effort: None,
    }))
  );
}

fn filtered_ids(picker: &ModelPicker) -> Vec<String> {
  picker
    .filtered
    .iter()
    .map(|&index| picker.all_models[index].id.to_string())
    .collect()
}

#[test]
fn version_key_parses_the_catalog_id_formats() {
  // Hyphen- and dot-joined releases, letter-glued versions, dated
  // snapshots, namespaced ids, and digit-free ids.
  assert_eq!(version_key("claude-opus-5-5"), vec!["5", "5"]);
  assert_eq!(version_key("claude-opus-5.5"), vec!["5", "5"]);
  assert_eq!(version_key("glm-5.3"), vec!["5", "3"]);
  assert_eq!(version_key("glm-5p2"), vec!["5", "2"]);
  assert_eq!(version_key("qwen3.5-plus"), vec!["3", "5"]);
  assert_eq!(version_key("deepseek-v4"), vec!["4"]);
  assert_eq!(version_key("minimax-m2.7"), vec!["2", "7"]);
  assert_eq!(version_key("mimo-v2.5"), vec!["2", "5"]);
  assert_eq!(version_key("kimi-k2.7-code"), vec!["2", "7"]);
  assert_eq!(version_key("o3-mini"), vec!["3"]);
  assert_eq!(version_key("x-ai/grok-4.20"), vec!["4", "20"]);
  assert_eq!(
    version_key("gpt-4o-2024-05-13"),
    vec!["4", "2024", "05", "13"]
  );
  assert_eq!(
    version_key("claude-opus-4-5-20251101"),
    vec!["4", "5", "20251101"]
  );
  assert_eq!(version_key("anthropic/claude-opus-4.7"), vec!["4", "7"]);
  assert_eq!(
    version_key("us.anthropic.claude-opus-4-6-v1:0"),
    vec!["4", "6", "1", "0"]
  );
  assert_eq!(version_key("claude-opus-latest"), Vec::<String>::new());
  assert_eq!(version_key("auto-beta"), Vec::<String>::new());
  // Overlong digit runs (beyond `u64`) are preserved, not dropped.
  assert_eq!(
    version_key("model-18446744073709551616"),
    vec!["18446744073709551616"]
  );
}

#[test]
fn version_desc_orders_runs_newest_first() {
  // Higher versions first; digit value, not text.
  assert_eq!(
    version_desc(&version_key("model-5.5"), &version_key("model-4.7")),
    std::cmp::Ordering::Less
  );
  assert_eq!(
    version_desc(&version_key("model-2"), &version_key("model-10")),
    std::cmp::Ordering::Greater
  );
  // The dated snapshot of a release leads its undated alias.
  assert_eq!(
    version_desc(
      &version_key("model-4-5-20251101"),
      &version_key("model-4-5")
    ),
    std::cmp::Ordering::Less
  );
  // Ids without a version trail every versioned match.
  assert_eq!(
    version_desc(&version_key("model-latest"), &version_key("model-3-8")),
    std::cmp::Ordering::Greater
  );
  // Leading zeros compare by value.
  assert_eq!(
    version_desc(&version_key("model-05"), &version_key("model-5")),
    std::cmp::Ordering::Equal
  );
  // Digit runs beyond `u64` keep their numeric order.
  assert_eq!(
    version_desc(
      &version_key("model-18446744073709551616"),
      &version_key("model-2")
    ),
    std::cmp::Ordering::Less
  );
  assert_eq!(
    version_desc(&version_key("model-4-7"), &version_key("model-4-7")),
    std::cmp::Ordering::Equal
  );
}

#[test]
fn search_ranks_version_descending() {
  let catalog = vec![
    model(
      "local-inference",
      "anthropic/claude-opus-4.7",
      "Claude Opus 4.7",
      false,
      None,
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-5.5",
      "Claude Opus 5.5",
      false,
      None,
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-5-5",
      "Claude Opus 5 5",
      false,
      None,
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4-5-20251101",
      "Claude Opus 4.5 Snapshot",
      false,
      None,
    ),
  ];
  let mut picker = ModelPicker::new(picker_options(catalog));
  picker.set_query("opus");
  assert_eq!(
    filtered_ids(&picker),
    vec![
      "anthropic/claude-opus-5-5",
      "anthropic/claude-opus-5.5",
      "anthropic/claude-opus-4.7",
      "anthropic/claude-opus-4-5-20251101",
    ]
  );
}

#[test]
fn search_keeps_logged_in_providers_above_newer_matches() {
  let catalog = vec![
    model(
      "local-inference",
      "anthropic/claude-opus-4.7",
      "Claude Opus 4.7",
      false,
      None,
    ),
    model("other", "opus-9.9", "Opus 9.9", false, None),
  ];
  let mut options = picker_options(catalog);
  options.current = None;
  let mut picker = ModelPicker::new(options);
  picker.set_query("opus");
  assert_eq!(
    filtered_ids(&picker),
    vec!["anthropic/claude-opus-4.7", "opus-9.9"]
  );
}

#[test]
fn search_ranks_version_above_the_current_model() {
  // The version tier outranks the current-model marker: searching
  // `opus` lists 4.8 first even when 4.7 is the session's model.
  let catalog = vec![
    model(
      "local-inference",
      "anthropic/claude-opus-4.7",
      "Claude Opus 4.7",
      false,
      None,
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4.8",
      "Claude Opus 4.8",
      false,
      None,
    ),
  ];
  let mut options = picker_options(catalog);
  options.current = Some(CurrentModel {
    provider: "local-inference".to_string(),
    model_id: "anthropic/claude-opus-4.7".to_string(),
  });
  let mut picker = ModelPicker::new(options);
  picker.set_query("opus");
  assert_eq!(
    filtered_ids(&picker),
    vec!["anthropic/claude-opus-4.8", "anthropic/claude-opus-4.7"]
  );
}

#[test]
fn search_keeps_recent_use_within_an_equal_version() {
  // Equal version runs keep the sub-tier tiebreakers: the recent-use
  // rank leads `4.7` over the id-sorted-first `4-7` spelling.
  let catalog = vec![
    model(
      "local-inference",
      "anthropic/claude-opus-4-7",
      "Claude Opus 4 7",
      false,
      None,
    ),
    model(
      "local-inference",
      "anthropic/claude-opus-4.7",
      "Claude Opus 4.7",
      false,
      None,
    ),
  ];
  let mut options = picker_options(catalog);
  options.current = None;
  options.recent_models = vec!["local-inference/anthropic/claude-opus-4.7".to_string()];
  let mut picker = ModelPicker::new(options);
  picker.set_query("opus");
  assert_eq!(
    filtered_ids(&picker),
    vec!["anthropic/claude-opus-4.7", "anthropic/claude-opus-4-7"]
  );
}

#[test]
fn search_compares_version_numbers_and_leaves_unversioned_ids_last() {
  // Digit runs compare by value (10 over 2) and ids without a
  // version trail every versioned match.
  let catalog = vec![
    model("local-inference", "z-model-2", "Z Model 2", false, None),
    model("local-inference", "z-model-10", "Z Model 10", false, None),
    model(
      "local-inference",
      "z-model-next",
      "Z Model Next",
      false,
      None,
    ),
  ];
  let mut picker = ModelPicker::new(picker_options(catalog));
  picker.set_query("model");
  assert_eq!(
    filtered_ids(&picker),
    vec!["z-model-10", "z-model-2", "z-model-next"]
  );
}

#[test]
fn search_ranks_preview_suffixed_ids_by_their_version() {
  // A prerelease suffix never hides the version: `hy4-preview`
  // outranks `hy3`.
  let catalog = vec![
    model("local-inference", "tencent/hy3", "HY3", false, None),
    model(
      "local-inference",
      "tencent/hy4-preview",
      "HY4 Preview",
      false,
      None,
    ),
  ];
  let mut picker = ModelPicker::new(picker_options(catalog));
  picker.set_query("hy");
  assert_eq!(
    filtered_ids(&picker),
    vec!["tencent/hy4-preview", "tencent/hy3"]
  );
}

#[test]
fn search_preserves_overlong_version_runs() {
  // A digit run beyond `u64` is a version like any other: the
  // oversized newer release leads, not trails, when text scores tie.
  let catalog = vec![
    model("local-inference", "model-2", "Model Two", false, None),
    model(
      "local-inference",
      "model-18446744073709551616",
      "Model Oversized",
      false,
      None,
    ),
  ];
  let mut picker = ModelPicker::new(picker_options(catalog));
  picker.set_query("model");
  assert_eq!(
    filtered_ids(&picker),
    vec!["model-18446744073709551616", "model-2"]
  );
}

fn long_name_catalog() -> Vec<CatalogModel> {
  vec![
    model("local-inference", "mock-1", "Mock 1", false, None),
    model(
      "local-inference",
      "tm/inkling-2-preview",
      "Thinking Machines: Inkling 2 Preview Edition",
      true,
      Some(opus_levels()),
    ),
    model(
      "local-inference",
      "tm/inkling-2-fast",
      "Thinking Machines: Inkling 2 Fast Edition",
      true,
      Some(opus_levels()),
    ),
  ]
}

#[test]
fn long_names_use_the_row_width() {
  let mut picker = ModelPicker::new(picker_options(long_name_catalog()));
  let rows = frame_text(&mut picker);
  for name in [
    "Thinking Machines: Inkling 2 Preview Edition",
    "Thinking Machines: Inkling 2 Fast Edition",
  ] {
    assert!(
      rows.iter().any(|row| row.contains(name)),
      "{name}: {rows:#?}"
    );
  }
}

#[test]
fn ctrl_r_preserves_scoped_models_when_catalog_order_changes() {
  let mut options = picker_options(vec![
    model("local-inference", "a", "A", false, None),
    with_metrics(
      model("local-inference", "b", "B", false, None),
      Some(90.0),
      None,
    ),
  ]);
  options.scoped_models = vec!["local-inference/a".to_string()];
  let mut picker = ModelPicker::new(options);
  let keys = kb();
  picker.handle_key("ctrl+r", &keys);
  assert_eq!(picker.key_at(picker.filtered[0]), "local-inference/a");

  picker.handle_key("alt+s", &keys);
  assert_eq!(picker.key_at(picker.filtered[0]), "local-inference/b");
  picker.handle_key("ctrl+r", &keys);
  picker.handle_key("alt+s", &keys);
  assert_eq!(picker.key_at(picker.filtered[0]), "local-inference/a");
}

#[test]
fn ctrl_r_cycles_the_metric_sort_columns() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  assert_eq!(picker.handle_key("ctrl+r", &kb()), ModelPickerAction::None);
  assert_eq!(picker.sort, SortMetric::Iq);
  let rows = frame_text(&mut picker);
  assert!(rows.iter().any(|row| row.contains("IQ")), "{rows:#?}");
  assert!(rows.iter().any(|row| row.contains("t/s")), "{rows:#?}");
  for expected in [
    SortMetric::Speed,
    SortMetric::Context,
    SortMetric::Price,
    SortMetric::Recommended,
  ] {
    assert_eq!(picker.handle_key("ctrl+r", &kb()), ModelPickerAction::None);
    assert_eq!(picker.sort, expected);
  }
}

#[test]
fn late_scope_and_effort_preserve_the_search_selection_and_user_edit() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  let sender = picker.request_state();
  assert!(picker.apply_pending_state().is_none());
  picker.set_query("opus");
  picker.handle_key("down", &kb());
  picker.handle_key("left", &kb());
  let selected = "local-inference/anthropic/claude-opus-4.7";
  let other = "local-inference/anthropic/claude-opus-4.6";
  sender
    .send(Ok(PickerState {
      scoped_models: vec![
        other.into(),
        selected.into(),
        "local-inference/mock-1".into(),
      ],
      thinking_level: Some(ModelThinkingLevel::High),
    }))
    .expect("open picker");
  assert!(matches!(picker.apply_pending_state(), Some(Ok(()))));
  assert!(picker.apply_pending_state().is_none());
  assert!(picker.scoped_side());
  assert_eq!(picker.query(), "opus");
  assert_eq!(picker.filtered_len(), 2);
  assert_eq!(picker.key_at(picker.filtered[picker.selected]), selected);
  assert_eq!(picker.effort_levels[other], ModelThinkingLevel::High);
  assert_eq!(picker.edited_effort[selected], ModelThinkingLevel::Low);
  assert_eq!(picker.effort_levels[selected], ModelThinkingLevel::Low);
}

#[test]
fn closing_the_picker_cancels_only_its_own_state_request() {
  let mut first = ModelPicker::new(picker_options(Vec::new()));
  let stale = first.request_state();
  drop(first);
  let mut second = ModelPicker::new(picker_options(Vec::new()));
  let active = second.request_state();
  assert!(stale.is_closed());
  assert!(!active.is_closed());
  active
    .send(Err(anyhow::anyhow!("state unavailable")))
    .expect("open picker");
  assert!(matches!(second.apply_pending_state(), Some(Err(_))));
  assert!(second.apply_pending_state().is_none());
}

#[test]
fn search_index_survives_metric_changes_and_invalidates_on_catalog_replacement() {
  let mut picker = ModelPicker::new(picker_options(battery_catalog()));
  picker.handle_key("ctrl+r", &kb());
  assert!(picker.search_fields.get().is_none());
  picker.set_query("opus");
  let ids = filtered_ids(&picker);
  picker.handle_key("ctrl+r", &kb());
  assert_eq!(filtered_ids(&picker), ids);
  picker.update_state(
    None,
    vec![model(
      "local-inference",
      "new-opus-9",
      "New Opus",
      false,
      None,
    )],
    configured(),
  );
  assert_eq!(filtered_ids(&picker), ["new-opus-9"]);
}
