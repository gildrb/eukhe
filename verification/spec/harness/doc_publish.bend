import Base
import ../../bend/doc_publish.bend as P

def bound() -> Nat:
  3n

def seen.of(eq: Bool) -> P.Seen:
  match eq:
    case True{}:
      P.Same{}
    case False{}:
      P.Moved{}

def seen(+b: Nat, d: Maybe<&2, Nat>) -> P.Seen:
  match d:
    case None{}:
      P.Gone{}
    case Some{v}:
      seen.of(Nat.is_eq(v, b))

def step.moved(left: Bool) -> P.Step:
  match left:
    case True{}:
      P.Rebase{}
    case False{}:
      P.Refuse{}

def step(n: Nat, s: P.Seen) -> P.Step:
  match s:
    case P.Same{}:
      P.Place{}
    case P.Gone{}:
      P.Refuse{}
    case P.Moved{}:
      step.moved(Nat.is_lt(n, bound()))

type Reread is Data:
  Reread{disk: Maybe<&2, Nat>, rebased: Maybe<&2, Nat>}

type Run is Data:
  Wrote{over: Maybe<&2, Nat>, read: Nat, with: Nat}
  Refused{}

def safe(r: Run) -> Bool:
  match r:
    case Wrote{o, b, c}:
      match o:
        case None{}:
          False{}
        case Some{v}:
          Nat.is_eq(v, b)
    case Refused{}:
      True{}
