use eukhe_bend::wire::{WireError, Writer};
use eukhe_bend::Entry;

/// What of the pinned kernel toolchain is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Have {
  /// The pinned uv release.
  pub(crate) uv: bool,
  /// The pinned Python.
  pub(crate) python: bool,
  /// The kernel env.
  pub(crate) env: bool,
}

/// One step of the setup, in order; the kernel starts after the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetupStep {
  /// Download the pinned uv release archive; it is checked against the
  /// pinned sha256 before it is unpacked.
  FetchUv,
  /// `uv python install` of the pinned version from the pinned download
  /// list; uv checks the archive against the pinned sha256 before it
  /// installs it.
  FetchPython,
  /// `uv venv --offline`: the kernel env from local files only, never
  /// the network.
  MakeEnv,
}

/// The steps for what the setup finds (the compiled Bend core's plan).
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
        // `tag_of` answers a tag below 4: this is 3.
        _ => Act::Run,
      });
    }
    Ok(acts)
  });
  eukhe_bend::expect_core(Entry::KernelLocal, steps_of(&actions))
}

/// One action of the core's plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
  /// The uv fetch; `true`: the archive is checked against the pinned
  /// sha256 before it is unpacked.
  FetchUv(bool),
  /// The Python fetch; `true`: uv checks the archive against the pinned
  /// sha256 before it installs it.
  FetchPython(bool),
  /// The env's making, from local files only.
  MakeEnv,
  /// The kernel starts.
  Run,
}

/// The steps the plan `acts` describes. A plan ends with the start and
/// starts the kernel nowhere else; before it come the uv fetch, the Python
/// fetch and the env's making, each at most once, in that order, every
/// fetch hashed.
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

/// Where a step stands in a setup.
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
