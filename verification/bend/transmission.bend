import Base

def rejected(status: Maybe<&2, Nat>) -> Bool:
  match status:
    case None{}:
      False{}
    case Some{+n}:
      Nat.is_ge(n, 400n) && Nat.is_lt(n, 500n)

def admit(durable: Bool, primary_lasting: Bool, candidate_lasting: Bool, unsent: Bool, emitted: Bool, status: Maybe<&2, Nat>) -> Bool:
  match durable primary_lasting candidate_lasting:
    case False{} _ _:
      True{}
    case True{} False{} False{}:
      Bool.not(emitted) && (unsent || rejected(status))
    case True{} _ _:
      False{}
