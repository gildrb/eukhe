use anyhow::Result;
use eukhe_bend::rules::{attack, verify};
use eukhe_bend::wire::NAT_MAX;
use eukhe_types::acceptance::{AcceptanceCheck, AcceptanceState, CheckSpec, StrengthBar};

use super::docs::{gauge_of, outcomes_at};
use super::ops::label_of;
use super::strength::{MAX_ATTACKS, MAX_BREAKS};

/// # Errors
/// Returns the compiled verifier's error if evidence replay fails.
pub fn delivery_evidence(acceptance: &AcceptanceState) -> Result<(bool, bool)> {
  let settled = !acceptance.claimed
    && acceptance.last_end.as_ref().is_some_and(|end| {
      end.at == acceptance.state && end.label == acceptance.label && end.label.passed()
    });
  Ok((settled, certified(acceptance)?))
}

fn certified(acceptance: &AcceptanceState) -> Result<bool> {
  let now = acceptance.state;
  if !(1..=NAT_MAX).contains(&now)
    || acceptance.checks.is_empty()
    || acceptance.attacks.len() > MAX_ATTACKS
    || acceptance
      .attacks
      .iter()
      .any(|mark| !(1..=NAT_MAX).contains(&mark.at))
  {
    return Ok(false);
  }
  let (admitted, assigned) = verify::act(
    verify::Actor::Owner,
    verify::Op::Assign {
      checks: u64::try_from(acceptance.checks.len())?,
    },
    &verify::Acceptance::default(),
  )?;
  if !admitted {
    return Ok(false);
  }
  let mut slots = assigned.slots;
  for (slot, check) in slots.iter_mut().zip(&acceptance.checks) {
    let Some(result) = check.result_at(now) else {
      return Ok(false);
    };
    if !valid_measurement(check, now) {
      return Ok(false);
    }
    *slot = verify::Slot::Judged {
      verdict: result.verdict,
      at: result.at,
    };
  }
  if acceptance.counterexample().is_some() {
    slots.push(verify::Slot::Judged {
      verdict: verify::Verdict::Refuted,
      at: now,
    });
  }
  if acceptance.checks.iter().any(|check| {
    matches!(
      check.spec,
      CheckSpec::Command { .. } | CheckSpec::Until { .. }
    )
  }) && !acceptance.attacks.iter().any(|mark| mark.at == now)
  {
    return Ok(false);
  }
  let checked = verify::label(now, &slots)?;
  let gauges: Vec<_> = acceptance.checks.iter().map(gauge_of).collect();
  let outcomes = outcomes_at(&acceptance.attacks, now);
  let label = label_of(attack::label(checked, now, &gauges, &outcomes)?);
  Ok(label.passed() && label == acceptance.label)
}

fn valid_measurement(check: &AcceptanceCheck, now: u64) -> bool {
  match check.spec.bar() {
    StrengthBar::Exempt | StrengthBar::Waived => check.strength.is_none(),
    StrengthBar::Needs(pct) => {
      pct <= 100
        && check.strength.as_ref().is_some_and(|mark| {
          mark.at == now
            && mark.caught <= mark.ran
            && mark.ran <= mark.planned
            && mark.planned <= MAX_BREAKS as u64
            && mark.survivors.len() as u64 <= mark.ran - mark.caught
        })
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde::Deserialize;
  use serde_json::json;

  #[test]
  fn a_passed_report_cannot_hide_stale_or_impossible_evidence() -> Result<()> {
    let mut report = json!({
      "state": 741, "revision": 2, "claimed": false, "tries": 0, "maxReturns": 1,
      "label": "checks_passed_unconfined",
      "lastEnd": {"at": 741, "endedAt": 91, "label": "checks_passed_unconfined"},
      "checks": [{
        "spec": {"kind": "command", "command": "make check", "strength": 90},
        "result": {"at": 741, "judgedAt": 88, "verdict": "confirmed", "summary": "ok", "evidence": "exit 0"},
        "strength": {"at": 741, "measuredAt": 89, "caught": 9, "ran": 10, "planned": 10}
      }],
      "attacks": [{"at": 740, "attackedAt": 87, "outcome": "survived", "note": "wrong replacement"}]
    });
    let replay =
      |value: &serde_json::Value| delivery_evidence(&AcceptanceState::deserialize(value)?);
    assert_eq!(replay(&report)?, (true, false));
    report["attacks"][0]["at"] = json!(741);
    report["attacks"][0]["outcome"] = json!("clean");
    assert_eq!(replay(&report)?, (true, true));
    report["attacks"][0]["outcome"] = json!("survived");
    assert_eq!(replay(&report)?, (true, false));
    report["attacks"][0]["outcome"] = json!("fails");
    assert_eq!(replay(&report)?, (true, false));
    report["attacks"] = json!([]);
    assert_eq!(replay(&report)?, (true, false));
    report["claimed"] = json!(true);
    assert_eq!(replay(&report)?, (false, false));
    report["claimed"] = json!(false);
    for (field, invalid) in [("caught", 11), ("planned", 9), ("at", 740), ("caught", 8)] {
      let previous = report["checks"][0]["strength"][field].take();
      report["checks"][0]["strength"][field] = json!(invalid);
      assert_eq!(replay(&report)?, (true, false));
      report["checks"][0]["strength"][field] = previous;
    }
    report["checks"][0]["result"] = json!(null);
    assert_eq!(replay(&report)?, (true, false));
    Ok(())
  }
}
