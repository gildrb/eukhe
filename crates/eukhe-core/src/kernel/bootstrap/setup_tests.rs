use super::SetupStep::{FetchPython, FetchUv, MakeEnv};
use super::*;

/// The compiled core's plan for each of the eight things a setup can
/// find: what is not there is fetched or made, in order, and nothing
/// else (law `kernel_plan_read_by_rust`).
#[test]
fn the_steps_come_from_the_compiled_core() {
  let have = |uv, python, env| Have { uv, python, env };
  let cases: [(Have, &[SetupStep]); 8] = [
    (have(true, true, true), &[]),
    (have(true, true, false), &[MakeEnv]),
    (have(true, false, true), &[FetchPython]),
    (have(true, false, false), &[FetchPython, MakeEnv]),
    (have(false, true, true), &[FetchUv]),
    (have(false, true, false), &[FetchUv, MakeEnv]),
    (have(false, false, true), &[FetchUv, FetchPython]),
    (have(false, false, false), &[FetchUv, FetchPython, MakeEnv]),
  ];
  for (have, steps) in cases {
    let Have { uv, python, env } = have;
    assert_eq!(
      setup_steps(have),
      steps,
      "uv {uv}, python {python}, env {env}"
    );
  }
}

/// A reply that is not a plan is malformed: a fetch that is not
/// hashed, no start at the end, a start before the end, a step out of
/// order or twice.
#[test]
fn a_reply_that_is_not_a_plan_is_malformed() {
  let replies: [&[Act]; 8] = [
    &[],
    &[Act::MakeEnv],
    &[Act::FetchUv(false), Act::Run],
    &[Act::FetchUv(true), Act::FetchPython(false), Act::Run],
    &[Act::Run, Act::Run],
    &[Act::Run, Act::MakeEnv, Act::Run],
    &[Act::MakeEnv, Act::FetchUv(true), Act::Run],
    &[Act::MakeEnv, Act::MakeEnv, Act::Run],
  ];
  for acts in replies {
    assert!(
      matches!(steps_of(acts), Err(WireError::Malformed { .. })),
      "{acts:?}"
    );
  }
  assert_eq!(
    steps_of(&[Act::FetchUv(true), Act::MakeEnv, Act::Run]).ok(),
    Some(vec![FetchUv, MakeEnv])
  );
}
