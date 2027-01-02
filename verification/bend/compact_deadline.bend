import Base

type Checkpoint is Data:
  Checkpoint{original: Nat, replacement: Nat, allowance: Nat, preserves: Bool, omissions_marked: Bool}

type Decision is Data:
  Cancel{}
  Proceed{}
  Recover{}
  DeadlineFailure{}

def decide(cancelled: Bool, expired: Bool, automatic: Bool, checkpoint: Maybe<&2, Checkpoint>) -> Decision:
  match cancelled expired automatic checkpoint:
    case True{} _ _ _:
      Cancel{}
    case False{} False{} _ _:
      Proceed{}
    case False{} True{} True{} Some{Checkpoint{original, +replacement, allowance, preserves, omissions_marked}}:
      Bool.pick(Decision, Nat.is_gt(replacement, allowance) || Nat.is_ge(replacement, original) || Bool.not(preserves) || Bool.not(omissions_marked), DeadlineFailure{}, Recover{})
    case False{} True{} _ _:
      DeadlineFailure{}
