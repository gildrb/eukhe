use eukhe_bend::wire::{WireError, Writer};
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Have {
  pub(crate) uv: bool,
  pub(crate) python: bool,
  pub(crate) env: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetupStep {
  FetchUv,
  FetchPython,
  MakeEnv,
}

pub(crate) fn setup_steps(have: Have) -> Vec<SetupStep> {
  let mut request = Writer::new();
  request
    .tag(0)
    .bool(have.uv)
    .bool(have.python)
    .bool(have.env);
  let actions = Entry::KernelLocal.evaluate(&mut request, |reader| {
    let count = reader.count()?;
    let mut acts = Vec::with_capacity(count.min(4));
    for _ in 0..count {
      acts.push(match reader.tag_of(4, "a setup action")? {
        0 => Act::FetchUv(reader.bool()?),
        1 => Act::FetchPython(reader.bool()?),
        2 => Act::MakeEnv,
        _ => Act::Run,
      });
    }
    Ok(acts)
  });
  eukhe_bend::expect_core(Entry::KernelLocal, steps_of(&actions))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
  FetchUv(bool),
  FetchPython(bool),
  MakeEnv,
  Run,
}

fn steps_of(acts: &[Act]) -> Result<Vec<SetupStep>, WireError> {
  let Some((Act::Run, before)) = acts.split_last() else {
    return Err(not_a_plan());
  };
  let steps = before
    .iter()
    .map(|act| match act {
      Act::FetchUv(true) => Ok(SetupStep::FetchUv),
      Act::FetchPython(true) => Ok(SetupStep::FetchPython),
      Act::MakeEnv => Ok(SetupStep::MakeEnv),
      Act::FetchUv(false) | Act::FetchPython(false) | Act::Run => Err(not_a_plan()),
    })
    .collect::<Result<Vec<_>, _>>()?;
  if steps.windows(2).all(|pair| place(pair[0]) < place(pair[1])) {
    Ok(steps)
  } else {
    Err(not_a_plan())
  }
}

fn place(step: SetupStep) -> u8 {
  match step {
    SetupStep::FetchUv => 0,
    SetupStep::FetchPython => 1,
    SetupStep::MakeEnv => 2,
  }
}

fn not_a_plan() -> WireError {
  WireError::Malformed {
    at: 0,
    expected: "a setup plan: the uv fetch, the Python fetch and the env's making, each at \
                   most once, in that order, every fetch hashed; then the start",
  }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
