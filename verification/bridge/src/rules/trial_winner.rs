use std::cmp::Ordering;

use crate::wire::{WireError, Writer};
use crate::{Entry, Error};

#[derive(Default)]
enum Leader {
  #[default]
  Empty,
  Unique {
    index: usize,
    gain: f64,
  },
  Tied {
    gain: f64,
  },
}

#[derive(Default)]
pub struct Selection {
  leader: Leader,
  seen: std::collections::HashSet<usize>,
}

pub struct Confirmation(usize);

enum State {
  Empty,
  Unique,
  Tied,
}

enum Observation {
  Skip,
  First,
  Less,
  Equal,
  Greater,
  ConfirmFailed,
  ConfirmEligible,
  Finish,
}

#[derive(Clone, Copy)]
enum Action {
  Keep,
  Replace,
  Tie,
  Reject,
  Report,
  Confirm,
}

fn decide(state: State, observation: Observation) -> Result<Action, Error> {
  let mut request = Writer::new();
  request.nat(state as u64).nat(observation as u64);
  Entry::TrialWinner.query(&mut request, |reader| {
    reader.choice(
      "a trial winner action",
      &[
        Action::Keep,
        Action::Replace,
        Action::Tie,
        Action::Reject,
        Action::Report,
        Action::Confirm,
      ],
    )
  })
}

impl Selection {
  fn state(&self) -> State {
    match self.leader {
      Leader::Empty => State::Empty,
      Leader::Unique { .. } => State::Unique,
      Leader::Tied { .. } => State::Tied,
    }
  }

  /// # Errors
  /// Returns an error if the core cannot advance the selection.
  pub fn observe(&mut self, index: usize, gain: Option<f64>) -> Result<(), Error> {
    if !self.seen.insert(index) {
      return Err(WireError::malformed("duplicate trial candidate").into());
    }
    let observation = match (&self.leader, gain) {
      (_, None) => Observation::Skip,
      (Leader::Empty, Some(_)) => Observation::First,
      (Leader::Unique { gain, .. } | Leader::Tied { gain }, Some(next)) => {
        match next.total_cmp(gain) {
          Ordering::Less => Observation::Less,
          Ordering::Equal => Observation::Equal,
          Ordering::Greater => Observation::Greater,
        }
      }
    };
    self.leader = match (decide(self.state(), observation)?, gain) {
      (Action::Keep, _) => return Ok(()),
      (Action::Replace, Some(gain)) => Leader::Unique { index, gain },
      (Action::Tie, Some(gain)) => Leader::Tied { gain },
      _ => return Err(WireError::malformed("a trial selection transition").into()),
    };
    Ok(())
  }

  /// # Errors
  /// Returns an error if the core cannot select a confirmation target.
  pub fn finish(self) -> Result<Option<Confirmation>, Error> {
    match (decide(self.state(), Observation::Finish)?, self.leader) {
      (Action::Reject, _) => Ok(None),
      (Action::Confirm, Leader::Unique { index, .. }) => Ok(Some(Confirmation(index))),
      _ => Err(WireError::malformed("a trial confirmation decision").into()),
    }
  }
}

impl Confirmation {
  #[must_use]
  pub fn index(&self) -> usize {
    self.0
  }

  /// # Errors
  /// Returns an error if the core cannot decide the fresh comparison.
  pub fn winner(self, gain: Option<f64>) -> Result<Option<usize>, Error> {
    let observation = if gain.is_some() {
      Observation::ConfirmEligible
    } else {
      Observation::ConfirmFailed
    };
    match decide(State::Unique, observation)? {
      Action::Reject => Ok(None),
      Action::Report => Ok(Some(self.0)),
      _ => Err(WireError::malformed("a confirmed trial verdict").into()),
    }
  }
}
