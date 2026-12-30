use super::*;

fn cohort(model: &str) -> Cohort {
  Cohort {
    model: model.to_owned(),
    cwd: "/work".to_owned(),
  }
}

fn kind(turn: &Turn) -> &'static str {
  match turn {
    Turn::Lead(_) => "lead",
    Turn::Follow(_) => "follow",
    Turn::Open => "open",
  }
}

/// The leader of a cohort goes at once, a sibling follows, another
/// cohort is not blocked; the leader's landing (after two reads in
/// flight) releases the follower and opens the cohort.
#[tokio::test(start_paused = true)]
async fn the_leader_landing_releases_its_followers() {
  let gate = FirstPromptGate::default();
  let leader = gate.turn(cohort("a/one"));
  let follower = gate.turn(cohort("a/one"));
  let other = gate.turn(cohort("b/two"));
  let kinds = [kind(&leader), kind(&follower), kind(&other)];
  let (Turn::Lead(leader), Turn::Follow(follower)) = (leader, follower) else {
    panic!("a leader and a follower: {kinds:?}");
  };
  let start = Instant::now();
  let mut reads = [LeaderRead::Running, LeaderRead::Idle, LeaderRead::Done].into_iter();
  let ((), waited) = tokio::join!(
    leader.watch(move || std::future::ready(reads.next().expect("a read"))),
    async {
      follower.wait(start + Duration::from_secs(60)).await;
      start.elapsed()
    }
  );
  assert_eq!(
    (kinds, waited, kind(&gate.turn(cohort("a/one")))),
    (["lead", "follow", "lead"], LANDING_POLL * 2, "open")
  );
}

/// A follower whose leader never lands goes at the cap, or at its
/// prompt deadline when that comes first.
#[tokio::test(start_paused = true)]
async fn a_follower_goes_at_the_cap_or_its_deadline() {
  let gate = FirstPromptGate::default();
  let _leader = gate.turn(cohort("a/one"));
  let mut waited = Vec::new();
  for deadline in [Duration::from_secs(60), Duration::from_secs(5)] {
    let Turn::Follow(follower) = gate.turn(cohort("a/one")) else {
      panic!("a follower");
    };
    let start = Instant::now();
    follower.wait(start + deadline).await;
    waited.push(start.elapsed());
  }
  assert_eq!(waited, vec![FOLLOWER_CAP, Duration::from_secs(5)]);
}

/// A leader that settles without a response (idle twice in a row)
/// opens its cohort; a leader dropped before its watch (its prompt
/// failed) releases its follower at once.
#[tokio::test(start_paused = true)]
async fn a_settled_or_failed_leader_releases_its_followers() {
  let gate = FirstPromptGate::default();
  let Turn::Lead(leader) = gate.turn(cohort("a/one")) else {
    panic!("a leader");
  };
  let start = Instant::now();
  let mut reads = [
    LeaderRead::Idle,
    LeaderRead::Running,
    LeaderRead::Idle,
    LeaderRead::Idle,
  ]
  .into_iter();
  leader
    .watch(move || std::future::ready(reads.next().expect("a read")))
    .await;
  let settled = (start.elapsed(), kind(&gate.turn(cohort("a/one"))));

  let Turn::Lead(leader) = gate.turn(cohort("b/two")) else {
    panic!("a leader");
  };
  let Turn::Follow(follower) = gate.turn(cohort("b/two")) else {
    panic!("a follower");
  };
  let start = Instant::now();
  drop(leader);
  follower.wait(start + Duration::from_secs(60)).await;
  assert_eq!(
    (settled, start.elapsed(), kind(&gate.turn(cohort("b/two")))),
    ((LANDING_POLL * 3, "open"), Duration::ZERO, "open")
  );
}
