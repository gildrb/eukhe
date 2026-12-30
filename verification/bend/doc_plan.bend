import Base

type Content is Data:
  Kept{}
  NewBase{}
  NewDelta{}

type Change is Data:
  NoChange{}
  Fresh{}
  OfLoaded{}

def content.pick(newer: Bool, ops: Bool) -> Content:
  match newer:
    case True{}:
      NewBase{}
    case False{}:
      match ops:
        case True{}:
          NewDelta{}
        case False{}:
          Kept{}

def content(stored: Nat, version: Nat, ops: Bool) -> Content:
  content.pick(Nat.is_lt(stored, version), ops)

def publishes(retire: Bool, change: Change, writes: Bool) -> Bool:
  match retire:
    case True{}:
      True{}
    case False{}:
      match change:
        case NoChange{}:
          True{}
        case Fresh{}:
          True{}
        case OfLoaded{}:
          writes
