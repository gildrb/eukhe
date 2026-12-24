import Base

type Sub is Data:
  InQueued{}
  InPlaced{entry: Nat}
  InAnswered{entry: Nat, answer: Nat}
  InDropped{entry: Maybe<&2, Nat>}
  WrQueued{}
  WrPlaced{entry: Nat}
  WrDropped{}

type Change is Data:
  Place{entry: Nat}
  Answer{answer: Nat}
  Drop{}

type Why is Data:
  NotQueued{}
  NotPlacedInput{}

type Out is Data:
  Stays{}
  Moves{next: Sub}
  Refused{why: Why}

def queued_input(c: Change) -> Out:
  match c:
    case Place{e}:
      Moves{InPlaced{e}}
    case Answer{a}:
      Refused{NotPlacedInput{}}
    case Drop{}:
      Moves{InDropped{None{}}}

def placed_input(e: Nat, c: Change) -> Out:
  match c:
    case Place{f}:
      Refused{NotQueued{}}
    case Answer{a}:
      Moves{InAnswered{e, a}}
    case Drop{}:
      Moves{InDropped{Some{e}}}

def queued_write(c: Change) -> Out:
  match c:
    case Place{e}:
      Moves{WrPlaced{e}}
    case Answer{a}:
      Refused{NotPlacedInput{}}
    case Drop{}:
      Moves{WrDropped{}}

def step(s: Sub, c: Change) -> Out:
  match s:
    case InQueued{}:
      queued_input(c)
    case InPlaced{e}:
      placed_input(e, c)
    case InAnswered{e, a}:
      Stays{}
    case InDropped{m}:
      Stays{}
    case WrQueued{}:
      queued_write(c)
    case WrPlaced{e}:
      Stays{}
    case WrDropped{}:
      Stays{}
