import Base
import ./wire.bend as W
import ./job.bend as M

type Wt is Data:
  Waiting{left: Nat}
  Final{turn: M.Turn}

type St is Data:
  Open{w: Wt}
  Shut{}

def put_turn(t: M.Turn) -> String:
  match t:
    case M.Waits{}:
      W.put_nat(0n, "")
    case M.Settles{}:
      W.put_nat(1n, "")
    case M.Detaches{}:
      W.put_nat(2n, "")

def take(left: Nat, t: M.Turn) -> St & String:
  match t:
    case M.Waits{}:
      (Open{Waiting{left}}, W.put_nat(0n, ""))
    case M.Settles{}:
      (Open{Final{M.Settles{}}}, W.put_nat(1n, ""))
    case M.Detaches{}:
      (Open{Final{M.Detaches{}}}, W.put_nat(2n, ""))

def open.end(whole: Bool, +b: Nat) -> St & String:
  match whole:
    case True{}:
      take(b, M.poll(Nat.is_eq(b, 0n), False{}))
    case False{}:
      (Shut{}, W.err("job_wait: malformed open"))

def open.go(r: W.Dec<Nat>) -> St & String:
  match r:
    case W.Got{b, s}:
      open.end(W.end(s), b)
    case W.Bad{}:
      (Shut{}, W.err("job_wait: malformed open"))

def open(input: String) -> St & String:
  open.go(W.get_nat(input))

def tick(left: Nat) -> St & String:
  match left:
    case 0n:
      take(0n, M.poll(True{}, False{}))
    case 1n++l:
      take(l, M.poll(Nat.is_eq(l, 0n), False{}))

def came(+left: Nat) -> St & String:
  take(left, M.poll(Nat.is_eq(left, 0n), True{}))

def step.wait(w: Wt, ready: Bool) -> St & String:
  match w:
    case Waiting{left}:
      match ready:
        case True{}:
          came(left)
        case False{}:
          tick(left)
    case Final{+t}:
      (Open{Final{t}}, put_turn(t))

def fail() -> String:
  W.err("job_wait: malformed event")

def step.tag(+w: Wt, t: Nat) -> St & String:
  match t:
    case 0n:
      step.wait(w, False{})
    case 1n:
      step.wait(w, True{})
    case 2n+p:
      (Open{w}, fail())

def step.end(whole: Bool, +w: Wt, t: Nat) -> St & String:
  match whole:
    case True{}:
      step.tag(w, t)
    case False{}:
      (Open{w}, fail())

def step.go(+w: Wt, r: W.Dec<Nat>) -> St & String:
  match r:
    case W.Got{t, s}:
      step.end(W.end(s), w, t)
    case W.Bad{}:
      (Open{w}, fail())

def step(st: St, input: String) -> St & String:
  match st:
    case Open{w}:
      step.go(w, W.get_nat(input))
    case Shut{}:
      (Shut{}, W.err("job_wait: the open was refused"))
