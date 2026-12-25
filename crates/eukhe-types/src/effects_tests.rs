use super::*;

/// The wire form: camelCase fields and kinds, no `resolution` while
/// it stands, `notRun` once corrected so; a ledger written before the
/// cause and the run were kept reads with none.
#[test]
fn an_unknown_effect_round_trips_its_wire_form() {
  let open = serde_json::json!({
      "id": "tool:call-1",
      "kind": "tool",
      "what": "bash: make deploy",
      "at": 1_700_000_000_000.0,
      "cause": "notRepeatSafe",
      "settledRun": 3,
  });
  let effect: UnknownEffect = serde_json::from_value(open.clone()).expect("open effect");
  assert_eq!(
    effect,
    UnknownEffect {
      id: "tool:call-1".to_owned(),
      kind: EffectKind::Tool,
      what: "bash: make deploy".to_owned(),
      at: 1_700_000_000_000.0,
      cause: Some(UnknownCause::NotRepeatSafe),
      settled_run: Some(3),
      resolution: None,
    }
  );
  assert_eq!(serde_json::to_value(&effect).expect("encodes"), open);
  let settled = UnknownEffect {
    resolution: Some(EffectResolution::NotRun),
    ..effect
  };
  assert_eq!(
    serde_json::to_value(&settled).expect("encodes")["resolution"],
    "notRun"
  );
  let older = serde_json::json!({
      "id": "job:7",
      "kind": "job",
      "what": "cargo build",
      "at": 0.0,
  });
  assert_eq!(
    serde_json::from_value::<UnknownEffect>(older).expect("older effect"),
    UnknownEffect {
      id: "job:7".to_owned(),
      kind: EffectKind::Job,
      what: "cargo build".to_owned(),
      at: 0.0,
      cause: None,
      settled_run: None,
      resolution: None,
    }
  );
}

/// The typed words read back as their resolution in any case; any
/// other word is none.
#[test]
fn resolution_words_read_back() {
  for resolution in [EffectResolution::Ran, EffectResolution::NotRun] {
    assert_eq!(
      EffectResolution::from_word(resolution.word()),
      Some(resolution)
    );
  }
  assert_eq!(
    EffectResolution::from_word("NOT-RUN"),
    Some(EffectResolution::NotRun)
  );
  assert_eq!(EffectResolution::from_word("notRun"), None);
}

fn job(cause: Option<UnknownCause>, settled_run: Option<u64>) -> UnknownEffect {
  UnknownEffect {
    id: "job:7".to_owned(),
    kind: EffectKind::Job,
    what: "cargo build".to_owned(),
    at: 0.0,
    cause,
    settled_run,
    resolution: None,
  }
}

fn ran(id: &str, command: &str, classes: &[EffectClass], agent: Option<&str>) -> RanEffect {
  RanEffect {
    id: id.to_owned(),
    key: format!("s1:{id}:0"),
    run: 2,
    kind: RanKind::ShellStep,
    command: command.to_owned(),
    classes: classes.to_vec(),
    agent: agent.map(str::to_owned),
    session_id: "s1".into(),
    at_ms: 5,
  }
}

/// The wire form: camelCase fields and classes, no `agent` for the
/// root.
#[test]
fn a_ran_effect_round_trips_its_wire_form() {
  let wire = serde_json::json!({
      "id": "e1",
      "key": "s1:e1:0",
      "run": 2,
      "kind": "shellStep",
      "command": "git push origin main",
      "classes": ["net"],
      "sessionId": "s1",
      "atMs": 5,
  });
  let effect = ran("e1", "git push origin main", &[EffectClass::Net], None);
  assert_eq!(serde_json::to_value(&effect).expect("encodes"), wire);
  assert_eq!(
    serde_json::from_value::<RanEffect>(wire).expect("decodes"),
    effect
  );
}

/// A run's report holds the steps it settled, oldest first, and no
/// model request.
#[test]
fn a_run_reports_only_the_steps_it_settled() {
  let request = UnknownEffect {
    id: "request:4:0".to_owned(),
    kind: EffectKind::Request,
    ..job(Some(UnknownCause::NoDedup), Some(2))
  };
  let earlier = UnknownEffect {
    id: "job:1".to_owned(),
    ..job(Some(UnknownCause::NotRepeatSafe), Some(1))
  };
  let first = UnknownEffect {
    id: "job:2".to_owned(),
    ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
  };
  let second = UnknownEffect {
    id: "tool:c3".to_owned(),
    kind: EffectKind::Write,
    ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
  };
  let ledger = [earlier, first.clone(), request, second.clone()];
  assert_eq!(
    treated_not_run(&ledger, 2).cloned().collect::<Vec<_>>(),
    [first, second]
  );
}

#[test]
fn shell_effects_map_to_their_classes() {
  assert_eq!(
    EffectClass::of_shell(ShellEffects::of(&ShellEffect::ALL)),
    EffectClass::ALL[..7].to_vec()
  );
}
