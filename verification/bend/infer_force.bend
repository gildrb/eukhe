import Base
import ./infer.bend as If

type Next is Data:
  Hit{}
  Again{}
  Fails{}

def flag(i: Nat, sup: Bool, free: Bool) -> Bool:
  match i:
    case 0n:
      Bool.and(sup, free)
    case 1n+j:
      sup

def after.miss(more: Bool) -> Next:
  match more:
    case True{}:
      Again{}
    case False{}:
      Fails{}

def after(i: Nat, r: Nat, c: Bool) -> Next:
  match c:
    case True{}:
      Hit{}
    case False{}:
      after.miss(Nat.is_lt(i, r))
