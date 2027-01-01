use super::*;

fn effect(id: &str, kind: EffectKind, resolution: Option<EffectResolution>) -> UnknownEffect {
  UnknownEffect {
    id: id.to_owned(),
    kind,
    what: format!("bash: {id}"),
    at: 0.0,
    cause: None,
    settled_run: None,
    resolution,
  }
}

/// Only a model request cut since the last ledger warns: a step
/// treated as not run waits for the end-of-run report, and a request
/// known before or corrected stays silent.
#[test]
fn only_newly_cut_requests_warn() {
  let known = [effect("r1", EffectKind::Request, None)];
  let next = [
    effect("r1", EffectKind::Request, None),
    effect("tool:c1", EffectKind::Tool, None),
    effect("r2", EffectKind::Request, None),
    effect("r3", EffectKind::Request, Some(EffectResolution::NotRun)),
  ];
  let cut: Vec<&str> = newly_cut_requests(&known, &next)
    .map(|effect| effect.id.as_str())
    .collect();
  assert_eq!(cut, ["r2"]);
}
