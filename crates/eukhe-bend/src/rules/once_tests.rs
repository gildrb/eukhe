use super::*;

/// A tool call cut mid-run: a `never` call is unknown (treated as not
/// run), a safe one runs again, a stopped run's is unknown whatever its
/// policy; the world showing it landed adopts it, showing it clean
/// launches it.
#[test]
fn a_cut_effect_is_decided_by_policy_and_world() {
  let cut = || [Record::Intended, Record::Started];
  let table: Vec<(Mode, Policy, Seen, Verdict)> = [
    (Mode::Resume, Policy::Never, Seen::Dark),
    (Mode::Resume, Policy::Safe, Seen::Dark),
    (Mode::Stop, Policy::Safe, Seen::Dark),
    (Mode::Resume, Policy::Never, Seen::Landed),
    (Mode::Stop, Policy::Never, Seen::Landed),
    (Mode::Resume, Policy::Never, Seen::Clean),
    (Mode::Stop, Policy::Never, Seen::Clean),
  ]
  .into_iter()
  .map(|(mode, policy, seen)| (mode, policy, seen, restart(cut(), mode, policy, seen).1))
  .collect();
  assert_eq!(
    table,
    vec![
      (Mode::Resume, Policy::Never, Seen::Dark, Verdict::Interrupt),
      (Mode::Resume, Policy::Safe, Seen::Dark, Verdict::Launch),
      (Mode::Stop, Policy::Safe, Seen::Dark, Verdict::Interrupt),
      (Mode::Resume, Policy::Never, Seen::Landed, Verdict::Adopt),
      (Mode::Stop, Policy::Never, Seen::Landed, Verdict::Adopt),
      (Mode::Resume, Policy::Never, Seen::Clean, Verdict::Launch),
      (Mode::Stop, Policy::Never, Seen::Clean, Verdict::Abandon),
    ]
  );
}

/// The life after each prefix of a journal, and the verdict of a
/// resume there: nothing before the intent, a launch before the start,
/// an interrupt after it, settled after the end, whatever follows.
#[test]
fn every_prefix_of_a_journal_has_its_verdict() {
  let journal = [
    Record::Intended,
    Record::Started,
    Record::Finished,
    Record::Started,
    Record::Unknown,
  ];
  let seen: Vec<(Life, Verdict)> = (0..=journal.len())
    .map(|n| {
      restart(
        journal[..n].iter().copied(),
        Mode::Resume,
        Policy::Never,
        Seen::Dark,
      )
    })
    .collect();
  assert_eq!(
    seen,
    vec![
      (Life::Absent, Verdict::Skip),
      (Life::Pending, Verdict::Launch),
      (Life::Running { again: 0 }, Verdict::Interrupt),
      (Life::Ran, Verdict::Settled),
      (Life::Ran, Verdict::Settled),
      (Life::Ran, Verdict::Settled),
    ]
  );
}

/// A keyed effect whose target drops every repeat of its key is sent
/// again while fewer than its cap, counted across restarts by the
/// starts on record.
#[test]
fn a_keyed_effect_is_sent_again_up_to_its_cap() {
  let mut effect = Effect::of([Record::Intended, Record::Started]);
  let policy = Policy::Keyed {
    dedup: Dedup::Lasting,
    cap: 2,
  };
  let mut verdicts = Vec::new();
  for _ in 0..3 {
    let verdict = effect.restart(Mode::Resume, policy, Seen::Dark);
    verdicts.push((effect.life(), verdict));
    if verdict == Verdict::Launch {
      effect.record(Record::Started);
    }
  }
  assert_eq!(
    verdicts,
    vec![
      (Life::Running { again: 0 }, Verdict::Launch),
      (Life::Running { again: 1 }, Verdict::Launch),
      (Life::Running { again: 2 }, Verdict::Interrupt),
    ]
  );
}

/// A keyed effect whose target has no declaration is never sent
/// again: a cut one is unknown (treated as not run), whatever its cap.
#[test]
fn a_keyed_effect_without_a_lasting_declaration_is_sent_once() {
  let mut effect = Effect::of([Record::Intended, Record::Started]);
  let policy = Policy::Keyed {
    dedup: Dedup::Undeclared,
    cap: 5,
  };
  assert_eq!(
    effect.restart(Mode::Resume, policy, Seen::Dark),
    Verdict::Interrupt
  );
}

/// Keys spell the scope and the id with their lengths: gluing them
/// differently gives another key.
#[test]
fn keys_of_different_effects_differ() {
  assert_eq!(key("s1", "t:9"), "2,s13,t:9");
  assert_ne!(key("ab", "c"), key("a", "bc"));
  assert_eq!(key("séance", ""), "6,séance0,");
  assert_eq!(
    key("request", "request:0123456789abcdef:12"),
    "7,request27,request:0123456789abcdef:12"
  );
}
