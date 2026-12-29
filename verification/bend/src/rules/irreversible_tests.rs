use eukhe_types::effects::EffectClass;

use super::{is_irreversible, record, this_run, Entry, Recorded};

fn entry(n: u64, key: &str, run: u64) -> Entry {
  Entry {
    n,
    key: key.to_owned(),
    run,
  }
}

#[test]
fn an_effect_is_irreversible_past_read_write_and_exec() {
  assert_eq!(
    (
      is_irreversible(&[]),
      is_irreversible(&[EffectClass::Read, EffectClass::Write, EffectClass::Exec]),
      is_irreversible(&[EffectClass::Exec, EffectClass::Net]),
      is_irreversible(&[EffectClass::Unknown]),
    ),
    (false, false, true, true)
  );
}

#[test]
fn recording_answers_the_known_id_or_the_next_one() {
  let ledger = [entry(1, "s:a:0", 1), entry(2, "s:b:0", 2)];
  assert_eq!(
    (
      record(&[], "s:a:0").unwrap(),
      record(&ledger, "s:b:0").unwrap(),
      record(&ledger, "s:c:1").unwrap(),
    ),
    (Recorded::New(1), Recorded::Known(2), Recorded::New(3))
  );
}

#[test]
fn the_end_list_is_the_runs_entries_in_order() {
  let ledger = [
    entry(1, "s:a:0", 1),
    entry(2, "s:b:0", 2),
    entry(3, "s:c:0", 1),
  ];
  assert_eq!(
    (
      this_run(&ledger, 1).unwrap(),
      this_run(&ledger, 2).unwrap(),
      this_run(&ledger, 3).unwrap(),
    ),
    (vec![1, 3], vec![2], vec![])
  );
}
