import Base
import ../../bend/wait_any.bend as M

def counts(+named: Bool, t: M.Tgt) -> Bool:
  match t:
    case M.Runs{}:
      False{}
    case M.Unread{}:
      True{}
    case M.Read{}:
      named

def none_settled(+named: Bool, ts: List<&2, M.Tgt>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case Con{t, rest}:
      Bool.and(Bool.not(counts(named, t)), none_settled(named, rest))

def is_runs(t: M.Tgt) -> Bool:
  match t:
    case M.Runs{}:
      True{}
    case M.Unread{}:
      False{}
    case M.Read{}:
      False{}

def some_runs(ts: List<&2, M.Tgt>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case Con{t, rest}:
      Bool.or(is_runs(t), some_runs(rest))

def route.of(notice: Bool) -> M.Route:
  match notice:
    case True{}:
      M.ToNotice{}
    case False{}:
      M.ToWaiter{}

def route(watched: Bool, wake: Bool) -> M.Route:
  route.of(Bool.and(Bool.not(watched), wake))

def cap() -> Nat:
  1800n

def timeout.of(within: Bool, t: Nat) -> Nat:
  match within:
    case True{}:
      t
    case False{}:
      cap()

def timeout(asked: Maybe<&2, Nat>) -> Nat:
  match asked:
    case None{}:
      cap()
    case Some{+t}:
      timeout.of(Nat.is_le(t, cap()), t)

def out_k(o: M.Out) -> Nat:
  match o:
    case M.Out{d, k}:
      k

def out_d(o: M.Out) -> M.D:
  match o:
    case M.Out{d, k}:
      d

def d_watchers(d: M.D) -> Nat:
  match d:
    case M.D{w, p}:
      w

def d_phase(d: M.D) -> M.Phase:
  match d:
    case M.D{w, p}:
      p

def out_watchers(o: M.Out) -> Nat:
  d_watchers(out_d(o))

def out_phase(o: M.Out) -> M.Phase:
  d_phase(out_d(o))

def is_sent(p: M.Phase) -> Bool:
  match p:
    case M.Live{}:
      False{}
    case M.Kept{}:
      False{}
    case M.Sent{}:
      True{}

def moved.of(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def moved(+a: M.Phase, +b: M.Phase) -> Nat:
  moved.of(Bool.and(Bool.not(is_sent(a)), is_sent(b)))

def placed(r: M.Route) -> M.Phase:
  match r:
    case M.ToNotice{}:
      M.Sent{}
    case M.ToWaiter{}:
      M.Kept{}

def watching(+w: Nat) -> Bool:
  Nat.is_gt(w, 0n)

def next(+wake: Bool, +w: Nat, e: M.Ev, p: M.Phase) -> M.Phase:
  match e:
    case M.Watch{}:
      p
    case M.Unwatch{}:
      match p:
        case M.Live{}:
          M.Live{}
        case M.Kept{}:
          placed(route(watching(w), wake))
        case M.Sent{}:
          M.Sent{}
    case M.Settles{}:
      match p:
        case M.Live{}:
          placed(route(watching(w), wake))
        case M.Kept{}:
          M.Kept{}
        case M.Sent{}:
          M.Sent{}
    case M.Taken{}:
      match p:
        case M.Live{}:
          M.Live{}
        case M.Kept{}:
          M.Sent{}
        case M.Sent{}:
          M.Sent{}

def step.at(+wake: Bool, +w: Nat, +p: M.Phase, +e: M.Ev) -> M.Out:
  +p2 = next(wake, w, e, p)
  M.Out{M.D{w, p2}, moved(p, p2)}

def watchers(+w: Nat, e: M.Ev) -> Nat:
  match e:
    case M.Watch{}:
      1n+w
    case M.Unwatch{}:
      Nat.sub(w, 1n)
    case M.Settles{}:
      w
    case M.Taken{}:
      w

def step(+wake: Bool, d: M.D, +e: M.Ev) -> M.Out:
  match d:
    case M.D{+w, +p}:
      step.at(wake, watchers(w, e), p, e)

def deliveries(es: List<&2, M.Ev>, +wake: Bool, d: M.D) -> Nat:
  match es:
    case Nil{}:
      0n
    case Con{e, rest}:
      +o = step(wake, d, e)
      Nat.add(out_k(o), deliveries(rest, wake, out_d(o)))
