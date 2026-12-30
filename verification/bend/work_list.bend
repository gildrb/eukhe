import Base

type Outcome is Data:
  Finished{}
  Stopped{left: List<&2, Nat>}

def open(done: List<&2, Bool>, +i: Nat) -> List<&2, Nat>:
  match done:
    case Nil{}:
      []
    case d <> t:
      match d:
        case True{}:
          open(t, 1n+i)
        case False{}:
          i <> open(t, 1n+i)

def of_open(left: List<&2, Nat>) -> Outcome:
  match left:
    case Nil{}:
      Finished{}
    case x <> t:
      Stopped{x <> t}

def outcome(done: List<&2, Bool>) -> Outcome:
  of_open(open(done, 0n))
