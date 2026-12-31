use eukhe_types::cvar::{parse_script, Aliases, Binds, ExpandError};
use serde_json::json;

use super::table::{DECLS, STEERING_MODE};
use super::*;

const FLAG: Decl = Decl {
  id: "flag",
  ty: CvarType::Bool,
  scope: CvarScope::Local,
  persist: true,
  replicate: false,
  init: Init::Bool(false),
};
const LIMIT: Decl = Decl {
  id: "limit",
  ty: CvarType::Nat,
  scope: CvarScope::Global,
  persist: false,
  replicate: true,
  init: Init::Nat(7),
};
const MODE: Decl = Decl {
  id: "nested.mode",
  ty: CvarType::Choice(&["a", "b"]),
  scope: CvarScope::Local,
  persist: false,
  replicate: true,
  init: Init::Text("a"),
};
static TEST_DECLS: &[Decl] = &[FLAG, LIMIT, MODE];
static TEST_REGISTRY: LazyLock<Registry> =
  LazyLock::new(|| Registry::new(TEST_DECLS).expect("the test table is a registry"));

fn set(id: &str, value: Value) -> Set {
  Set {
    id: id.to_string(),
    value,
  }
}

fn run(cvars: &mut Cvars, target: Target, script: &str) -> Vec<CvarError> {
  let (commands, parse_errors) = parse_script(script);
  assert_eq!(parse_errors, Vec::new());
  cvars.execute(
    target,
    &commands,
    &mut Aliases::default(),
    &mut Binds::default(),
  )
}

#[test]
fn the_table_is_a_registry() {
  assert!(Registry::new(DECLS).is_ok());
  assert_eq!(registry().find(STEERING_MODE.id), Some(&STEERING_MODE));
}

#[test]
fn a_registry_refusal_names_the_cvar() {
  static DUPLICATE: &[Decl] = &[FLAG, LIMIT, FLAG];
  static WRONG_DEFAULT: &[Decl] = &[
    FLAG,
    Decl {
      init: Init::Text("c"),
      ..MODE
    },
  ];
  assert_eq!(
    [
      Registry::new(DUPLICATE).err(),
      Registry::new(WRONG_DEFAULT).err(),
    ],
    [
      Some(RegistryError::Duplicate { id: "flag" }),
      Some(RegistryError::BadDefault { id: "nested.mode" }),
    ]
  );
}

const EFFECTS: Decl = Decl {
  id: "effects",
  ty: CvarType::ChoiceList(&["read", "write"]),
  scope: CvarScope::Local,
  persist: false,
  replicate: false,
  init: Init::List(&["read"]),
};

#[test]
fn a_choice_list_admits_only_its_options() {
  static BAD_ITEM: &[Decl] = &[Decl {
    init: Init::List(&["read", "fly"]),
    ..EFFECTS
  }];
  static GOOD: &[Decl] = &[EFFECTS];
  static REGISTRY: LazyLock<Registry> = LazyLock::new(|| Registry::new(GOOD).expect("a registry"));
  let cvars = Cvars::new(&REGISTRY, Sets::default());
  assert_eq!(
    (
      Registry::new(BAD_ITEM).err(),
      cvars.value(&EFFECTS),
      cvars.check(LayerKind::Agent, "effects", "read, write"),
      cvars.check(LayerKind::Agent, "effects", r#"["write"]"#),
      cvars.check(LayerKind::Agent, "effects", "read,fly"),
    ),
    (
      Some(RegistryError::BadDefault { id: "effects" }),
      json!(["read"]),
      Ok(set("effects", json!(["read", "write"]))),
      Ok(set("effects", json!(["write"]))),
      Err(CvarError::BadValue {
        id: "effects".to_string(),
        value: "read,fly".to_string(),
        expected: "a list of read, write".to_string(),
      }),
    )
  );
}

#[test]
fn document_selection_uses_current_values_and_scope() {
  static LOCAL: &[Decl] = &[Decl {
    scope: CvarScope::Local,
    ..LIMIT
  }];
  let local = Registry::new(LOCAL).expect("a local limit");
  let global = Registry::new(&[LIMIT]).expect("a global limit");
  for (project, user) in [(9, 3), (10, 4)] {
    let merged = json!({"limit": project});
    let settings = json!({"limit": user});
    assert_eq!(
      document_sets(&local, &merged, &settings),
      Sets(vec![set("limit", json!(project))])
    );
    assert_eq!(
      document_sets(&global, &merged, &settings),
      Sets(vec![set("limit", json!(user))])
    );
  }
}

#[test]
fn document_changes_recheck_type_and_boolean_value() {
  for flag in [true, false] {
    let valid = json!({"flag": flag, "nested": {"mode": "b"}});
    assert_eq!(
      document_sets(&TEST_REGISTRY, &valid, &Value::Null),
      Sets(vec![
        set("flag", json!(flag)),
        set("nested.mode", json!("b"))
      ])
    );
    let invalid = json!({"flag": flag, "nested": {"mode": "c"}});
    assert_eq!(
      document_sets(&TEST_REGISTRY, &invalid, &Value::Null),
      Sets(vec![set("flag", json!(flag))])
    );
  }
}

#[test]
fn document_paths_keep_overlapping_values_in_declaration_order() {
  static PATHS: &[Decl] = &[
    MODE,
    LIMIT,
    Decl {
      id: "nested",
      ty: CvarType::Json,
      init: Init::Null,
      ..FLAG
    },
    Decl {
      id: "nested.more.enabled",
      ..FLAG
    },
  ];
  let registry = Registry::new(PATHS).expect("overlapping paths");
  let nested = json!({"mode": "b", "more": {"enabled": true}});
  let document = json!({"limit": 4, "nested": nested, "nested.mode": "a"});
  assert_eq!(
    document_sets(&registry, &document, &document),
    Sets(vec![
      set("nested.mode", json!("b")),
      set("limit", json!(4)),
      set("nested", nested),
      set("nested.more.enabled", json!(true)),
    ])
  );
  let literal = json!({"nested.mode": "b", "nested": null, "limit": 9});
  assert_eq!(
    document_sets(&registry, &literal, &json!([])),
    Sets::default()
  );
}

#[test]
fn root_values_follow_current_references_types_and_flags() {
  for (limit, mode, flag) in [(3, "a", true), (9, "b", true), (9, "b", false)] {
    let config = Sets(vec![
      set("limit", json!(limit)),
      set("nested.mode", json!(mode)),
      set("flag", json!(flag)),
    ]);
    let root = Cvars::new(&TEST_REGISTRY, config);
    assert_eq!(root.layered(&LIMIT), Some(json!(limit)));
    assert_eq!(root.layered(&MODE), Some(json!(mode)));
    assert_eq!(root.layered(&FLAG), Some(json!(flag)));
  }
  let invalid = Sets(vec![
    set("limit", json!("9")),
    set("nested.mode", json!("c")),
    set("flag", json!("false")),
  ]);
  let root = Cvars::new(&TEST_REGISTRY, invalid);
  for decl in TEST_DECLS {
    assert_eq!(root.layered(decl), None);
    assert_eq!(root.value(decl), decl.init.value());
  }
}

#[test]
fn replacing_a_config_binding_does_not_carry_over_the_previous_id() {
  let first = Cvars::new(&TEST_REGISTRY, Sets(vec![set("nested.mode", json!("b"))]));
  assert_eq!(first.layered(&MODE), Some(json!("b")));
  let second = Cvars::new(&TEST_REGISTRY, Sets(vec![set("limit", json!(5))]));
  assert_eq!(second.layered(&MODE), None);
  assert_eq!(second.layered(&LIMIT), Some(json!(5)));
}

#[test]
fn root_selection_does_not_override_agent_layers_or_other_tables() {
  static OTHER: LazyLock<Registry> = LazyLock::new(|| {
    Registry::new(&[
      Decl {
        init: Init::Bool(true),
        ..FLAG
      },
      LIMIT,
      MODE,
    ])
    .expect("a registry with a different default")
  });
  let mut root = Cvars::new(&TEST_REGISTRY, Sets::default());
  assert!(!root.bool(&FLAG));
  assert!(Cvars::new(&OTHER, Sets::default()).bool(&FLAG));
  root.set_family(vec![AgentLayer {
    profile: Sets(vec![set("flag", json!(true))]),
    sets: Sets(vec![set("limit", json!(42))]),
  }]);
  assert!(root.bool(&FLAG));
  assert_eq!(root.nat(&LIMIT), 7);
  let mut child = root.child();
  assert!(child.bool(&FLAG));
  assert_eq!(run(&mut child, Target::Sets, "set flag false"), []);
  assert_eq!(child.layered(&FLAG), Some(json!(false)));
}

#[test]
fn layers_resolve_default_config_profile_and_sets_in_order() {
  let config = document_sets(
    &TEST_REGISTRY,
    &json!({"limit": 9, "nested": {"mode": "b"}, "flag": "not a bool"}),
    &json!({"limit": 3}),
  );
  assert_eq!(
    config,
    Sets(vec![set("limit", json!(3)), set("nested.mode", json!("b"))])
  );
  let mut root = Cvars::new(&TEST_REGISTRY, config);
  let errors = run(
    &mut root,
    Target::Sets,
    "set nested.mode a; set limit 1; set flag maybe; set nope 1",
  );
  assert_eq!(
    errors,
    vec![
      CvarError::Global {
        id: "limit".to_string()
      },
      CvarError::BadValue {
        id: "flag".to_string(),
        value: "maybe".to_string(),
        expected: "a bool".to_string()
      },
      CvarError::Undeclared {
        id: "nope".to_string()
      },
    ]
  );
  let mut child = root.child();
  let inherited = (child.value(&MODE), child.value(&LIMIT), child.value(&FLAG));
  run(
    &mut child,
    Target::Profile,
    "set flag true; set nested.mode b",
  );
  let profiled = (child.value(&MODE), child.value(&FLAG));
  run(&mut child, Target::Sets, "set nested.mode a");
  assert_eq!(
    (inherited, profiled, child.value(&MODE), root.value(&FLAG)),
    (
      (json!("a"), json!(3), json!(false)),
      (json!("b"), json!(true)),
      json!("a"),
      json!(false)
    )
  );
}

#[test]
fn a_toggle_flips_a_bool_and_names_why_it_cannot() {
  let mut cvars = Cvars::new(&TEST_REGISTRY, Sets::default());
  let errors = run(
    &mut cvars,
    Target::Sets,
    "toggle flag; toggle limit; toggle nested.mode; toggle nope",
  );
  assert_eq!(
    (cvars.value(&FLAG), cvars.agent().sets.clone(), errors),
    (
      json!(true),
      Sets(vec![set("flag", json!(true))]),
      vec![
        CvarError::Global {
          id: "limit".to_string()
        },
        CvarError::NotBool {
          id: "nested.mode".to_string()
        },
        CvarError::Undeclared {
          id: "nope".to_string()
        },
      ]
    )
  );
}

#[test]
fn the_written_sets_map_back_to_their_values() {
  let mut agent = Cvars::new(&TEST_REGISTRY, Sets::default());
  run(&mut agent, Target::Sets, "set flag true; set nested.mode b");
  assert_eq!(
    agent.agent().sets.written(&TEST_REGISTRY, Flag::Persist),
    Sets(vec![set("flag", json!(true))])
  );
}

#[test]
fn an_alias_runs_its_body_and_a_cycle_or_an_unknown_alias_runs_nothing() {
  let mut cvars = Cvars::new(&TEST_REGISTRY, Sets::default());
  let (commands, _) = parse_script(
    "alias on \"set flag true; set nested.mode b\"\n\
         alias loop \"loop\"\n\
         on\n\
         loop\n\
         gone",
  );
  let errors = cvars.execute(
    Target::Sets,
    &commands,
    &mut Aliases::default(),
    &mut Binds::default(),
  );
  assert_eq!(
    (errors, cvars.agent().sets.clone()),
    (
      vec![
        CvarError::Expand(ExpandError::Cycle {
          alias: "loop".to_string()
        }),
        CvarError::Expand(ExpandError::Unknown {
          alias: "gone".to_string()
        }),
      ],
      Sets(vec![
        set("flag", json!(true)),
        set("nested.mode", json!("b"))
      ])
    )
  );
}
