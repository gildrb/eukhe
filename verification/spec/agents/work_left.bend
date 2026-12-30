import Base
import ../../bend/progress.bend as Pg
import ../../bend/work_left.bend as Wl
import ../../bend/wire.bend as Wr

def stopped(s: Pg.Run) -> Bool:
  match s:
    case Pg.Go{k}:
      False{}
    case Pg.Stop{k}:
      True{}
    case Pg.Steer{k}:
      False{}

def no_step(n: Nat) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n+m:
      False{}

def kept(f: Wl.Facts) -> Bool:
  match f:
    case Wl.Facts{d, q, a, b, s, n, r}:
      Bool.or(d, Bool.or(q, Bool.or(Bool.not(a), Bool.or(Bool.not(b), Bool.or(stopped(s), no_step(n))))))

def judged(+f: Wl.Facts) -> Bool:
  Bool.not(kept(f))

def reading_of(f: Wl.Facts) -> Wl.Reading:
  match f:
    case Wl.Facts{d, q, a, b, s, n, r}:
      r

def left_of(f: Wl.Facts) -> Nat:
  match f:
    case Wl.Facts{d, q, a, b, s, n, r}:
      n

def reading_left(r: Wl.Reading) -> Bool:
  match r:
    case Wl.Unread{}:
      False{}
    case Wl.Finished{}:
      False{}
    case Wl.Left{}:
      True{}
    case Wl.Unjudged{}:
      False{}

def reading_unread(r: Wl.Reading) -> Bool:
  match r:
    case Wl.Unread{}:
      True{}
    case Wl.Finished{}:
      False{}
    case Wl.Left{}:
      False{}
    case Wl.Unjudged{}:
      False{}

def continue_due(+f: Wl.Facts) -> Bool:
  Bool.and(judged(f), reading_left(reading_of(f)))

def ask_due(+f: Wl.Facts) -> Bool:
  Bool.and(judged(f), reading_unread(reading_of(f)))

def continues(s: Wl.Step) -> Bool:
  match s:
    case Wl.Continue{m}:
      True{}
    case Wl.Yield{}:
      False{}
    case Wl.Ask{}:
      False{}

def asks(s: Wl.Step) -> Bool:
  match s:
    case Wl.Continue{m}:
      False{}
    case Wl.Yield{}:
      False{}
    case Wl.Ask{}:
      True{}

def steps_before(+f: Wl.Facts, s: Wl.Step) -> Nat:
  match s:
    case Wl.Continue{m}:
      1n+m
    case Wl.Yield{}:
      left_of(f)
    case Wl.Ask{}:
      left_of(f)

def w_stall(s: Pg.Run, rest: String) -> String:
  match s:
    case Pg.Go{k}:
      Wr.put_nat(0n, Wr.put_nat(k, rest))
    case Pg.Stop{k}:
      Wr.put_nat(1n, Wr.put_nat(k, rest))
    case Pg.Steer{k}:
      Wr.put_nat(2n, Wr.put_nat(k, rest))

def w_reading(r: Wl.Reading, rest: String) -> String:
  match r:
    case Wl.Unread{}:
      Wr.put_nat(0n, rest)
    case Wl.Finished{}:
      Wr.put_nat(1n, rest)
    case Wl.Left{}:
      Wr.put_nat(2n, rest)
    case Wl.Unjudged{}:
      Wr.put_nat(3n, rest)

def w_req(f: Wl.Facts, rest: String) -> String:
  match f:
    case Wl.Facts{d, q, a, b, s, n, r}:
      Wr.put_bool(d, Wr.put_bool(q, Wr.put_bool(a, Wr.put_bool(b, w_stall(s, Wr.put_nat(n, w_reading(r, rest)))))))

def w_step(s: Wl.Step, rest: String) -> String:
  match s:
    case Wl.Continue{m}:
      Wr.put_nat(0n, Wr.put_nat(m, rest))
    case Wl.Yield{}:
      Wr.put_nat(1n, rest)
    case Wl.Ask{}:
      Wr.put_nat(2n, rest)
