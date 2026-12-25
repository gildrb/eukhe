import Base
import ../../base/logic/logic.bend as Logic
import ../../../bend/cron.bend as Cr

def cron.pc.or_false_r(a: Bool, h: {Bool.or(a, False{}) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      h

def cron_step.pc.absurd(-A: Type, e: {True{} == False{} : Bool}) -> A:
  Logic.absurd_true(A, e)

def cron.pc.eq_of(a: Nat, b: Nat, h: {Nat.is_eq(a, b) == True{} : Bool}) -> {a == b : Nat}:
  match a b:
    case 0n 0n:
      {==}
    case 0n 1n+q:
      Logic.absurd({0n == 1n+q : Nat}, h)
    case 1n+p 0n:
      Logic.absurd({1n+p == 0n : Nat}, h)
    case 1n+p 1n+q:
      +e = cron.pc.eq_of(p, q, h)
      %e : {1n+p == 1n+_ : Nat}
      {==}

def pc.Below(+x: Nat, nx: Maybe<&2, Nat>) -> Type:
  match nx:
    case None{}:
      Unit
    case Some{n}:
      {Nat.is_lt(x, n) == True{} : Bool}

def pc.Live(rs: List<&2, Nat>, +dead: List<&2, Nat>) -> Type:
  match rs:
    case Nil{}:
      Unit
    case +o <> t:
      ({Cr.has(o, dead) == False{} : Bool} & pc.Live(t, dead))

def pc.Top(ss: List<&2, Nat>, +c: Nat, +nx: Maybe<&2, Nat>) -> Type:
  match ss:
    case Nil{}:
      Unit
    case +x <> t:
      ({Nat.is_le(x, c) == True{} : Bool} & pc.Below(x, nx))

def pc.top_none(+ss: List<&2, Nat>, +c: Nat, -nx: Maybe<&2, Nat>, t: pc.Top(ss, c, nx)) -> pc.Top(ss, c, None{}):
  match ss:
    case Nil{}:
      Unit{}
    case +x <> +u:
      (a, b) = t
      (a, Unit{})

def pc.dead_after(e: Cr.Ev, +dead: List<&2, Nat>) -> List<&2, Nat>:
  match e:
    case Cr.Die{p}:
      p <> dead
    case Cr.Take{p}:
      dead
    case Cr.Create{p, s}:
      dead
    case Cr.Recover{p}:
      dead
    case Cr.Finish{p, i, o}:
      dead
    case Cr.Abort{p}:
      dead
    case Cr.Cancel{p, i}:
      dead
    case Cr.Resume{p, i}:
      dead
    case Cr.Tick{d}:
      dead
    case Cr.RawJob{t}:
      dead
    case Cr.RawClaim{t}:
      dead
    case Cr.Corrupt{t}:
      dead
    case Cr.Pause{p, i}:
      dead
    case Cr.Stop{p, i}:
      dead
    case Cr.Delete{p, i}:
      dead
    case Cr.Edit{p, i, k}:
      dead

def cron.pc.void(-A: Type, e: Empty) -> A:
  match e:

def cron.pc.MD(m: Maybe<&2, Nat>, A: Type) -> Type:
  match m:
    case None{}:
      A
    case Some{x}:
      Unit

def pc.some_none(-A: Type, -x: Nat, e: {Some{x} == None{} : Maybe<&2, Nat>}) -> A:
  %e : cron.pc.MD(_, A)
  Unit{}

def pc.OnceG(s: Cr.Sched, ss: List<&2, Nat>, +nx: Maybe<&2, Nat>) -> Type:
  match s:
    case Cr.Once{d}:
      match ss:
        case Nil{}:
          Unit
        case x <> t:
          ({t == Nil{} : List<&2, Nat>} & {nx == None{} : Maybe<&2, Nat>})
    case Cr.Every{q}:
      Unit

def pc.Act2(st: Cr.Status, +k: Nat) -> Data:
  match st:
    case Cr.Active{}:
      {Nat.is_lt(k, Cr.CAP()) == True{} : Bool}
    case Cr.Paused{}:
      {Nat.is_le(k, Cr.CAP()) == True{} : Bool}
    case Cr.Finished{}:
      {Nat.is_le(k, Cr.CAP()) == True{} : Bool}
    case Cr.Cancelled{}:
      {Nat.is_le(k, Cr.CAP()) == True{} : Bool}

def pc.Cnt(+st: Cr.Status, +k: Nat, +h: List<&2, Cr.Mark>) -> Type:
  ({k == Cr.trail(h) : Nat} & pc.Act2(st, k))

def pc.G(+c: Nat, +dead: List<&2, Nat>, j: Cr.Job) -> Type:
  match j:
    case Cr.Job{i, +s, +st, +nx, k, cl, +rs, +ss, h}:
      (Cr.Held(rs, cl) & (pc.Live(rs, dead) & (Cr.Desc(ss) & (pc.Top(ss, c, nx) & (pc.OnceG(s, ss, nx) & (pc.Cnt(st, k, h) & Cr.EndsOf(s, st, rs)))))))

def pc.AllG(+c: Nat, +dead: List<&2, Nat>, rs: List<&2, Cr.Rec>) -> Type:
  match rs:
    case Nil{}:
      Unit
    case r <> t:
      match r:
        case Cr.Known{j}:
          (pc.G(c, dead, j) & pc.AllG(c, dead, t))
        case Cr.Raw{x}:
          pc.AllG(c, dead, t)

def pc.Inv(s: Cr.S) -> Type:
  match s:
    case Cr.S{b, rs, rd, dead, c, n, a}:
      pc.AllG(c, dead, rs)

def pc.once_none(+s: Cr.Sched, +ss: List<&2, Nat>, -nx: Maybe<&2, Nat>, o: pc.OnceG(s, ss, nx)) -> pc.OnceG(s, ss, None{}):
  match s:
    case Cr.Once{d}:
      match ss:
        case Nil{}:
          Unit{}
        case +x <> +t:
          (a, b) = o
          (a, {==})
    case Cr.Every{q}:
      Unit{}

def pc.Alive(e: Cr.Ev, +dead: List<&2, Nat>) -> Data:
  match e:
    case Cr.Take{p}:
      {Cr.has(p, dead) == False{} : Bool}
    case Cr.Create{p, s}:
      Unit
    case Cr.Recover{p}:
      Unit
    case Cr.Finish{p, i, o}:
      Unit
    case Cr.Abort{p}:
      Unit
    case Cr.Die{p}:
      Unit
    case Cr.Cancel{p, i}:
      Unit
    case Cr.Resume{p, i}:
      Unit
    case Cr.Tick{d}:
      Unit
    case Cr.RawJob{t}:
      Unit
    case Cr.RawClaim{t}:
      Unit
    case Cr.Corrupt{t}:
      Unit
    case Cr.Pause{p, i}:
      Unit
    case Cr.Stop{p, i}:
      Unit
    case Cr.Delete{p, i}:
      Unit
    case Cr.Edit{p, i, k}:
      Unit

def pc.once_empty(+s: Cr.Sched, -nx: Maybe<&2, Nat>) -> pc.OnceG(s, Nil{}, nx):
  match s:
    case Cr.Once{d}:
      Unit{}
    case Cr.Every{q}:
      Unit{}
