import Base

def first() -> Nat:
  250n

def most() -> Nat:
  10000n

def next.cap(b: Bool, x: Nat) -> Nat:
  match b:
    case True{}:
      x
    case False{}:
      most()

def next(last: Maybe<&2, Nat>) -> Nat:
  match last:
    case None{}:
      first()
    case Some{d}:
      +x = Nat.mul(2n, d)
      next.cap(Nat.is_le(x, most()), x)
