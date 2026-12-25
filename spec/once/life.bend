import Base
import ../../bend/once.bend as O

type End is Data:
  Returned{}
  Untold{}
  Unrun{}

def end_of(r: O.Rec) -> Maybe<&2, End>:
  match r:
    case O.Intended{}:
      None{}
    case O.Started{}:
      None{}
    case O.Finished{}:
      Some{Returned{}}
    case O.Unknown{}:
      Some{Untold{}}
    case O.Unstarted{}:
      Some{Unrun{}}

def first_end.or(e: Maybe<&2, End>, later: Maybe<&2, End>) -> Maybe<&2, End>:
  match e:
    case None{}:
      later
    case Some{x}:
      Some{x}

def first_end(j: List<&2, O.Rec>) -> Maybe<&2, End>:
  match j:
    case Nil{}:
      None{}
    case Con{r, t}:
      first_end.or(end_of(r), first_end(t))

def is_start(r: O.Rec) -> Nat:
  match r:
    case O.Intended{}:
      0n
    case O.Started{}:
      1n
    case O.Finished{}:
      0n
    case O.Unknown{}:
      0n
    case O.Unstarted{}:
      0n

def starts(j: List<&2, O.Rec>) -> Nat:
  match j:
    case Nil{}:
      0n
    case Con{r, t}:
      Nat.add(is_start(r), starts(t))

def any(j: List<&2, O.Rec>) -> Bool:
  match j:
    case Nil{}:
      False{}
    case Con{r, t}:
      True{}

def life_spec.unlaunched(some: Bool) -> O.Life:
  match some:
    case True{}:
      O.Pending{}
    case False{}:
      O.Absent{}

def life_spec.open(n: Nat, some: Bool) -> O.Life:
  match n:
    case 0n:
      life_spec.unlaunched(some)
    case 1n+k:
      O.Running{k}

def life_spec.ended(e: End) -> O.Life:
  match e:
    case Returned{}:
      O.Ran{}
    case Untold{}:
      O.Unsure{}
    case Unrun{}:
      O.Void{}

def life_spec.of(e: Maybe<&2, End>, n: Nat, some: Bool) -> O.Life:
  match e:
    case None{}:
      life_spec.open(n, some)
    case Some{x}:
      life_spec.ended(x)

def life_spec(+j: List<&2, O.Rec>) -> O.Life:
  life_spec.of(first_end(j), starts(j), any(j))

def more_spec(within: Bool) -> O.Verdict:
  match within:
    case True{}:
      O.Launch{}
    case False{}:
      O.Interrupt{}

def lasting(d: O.Dedup) -> Bool:
  match d:
    case O.Undeclared{}:
      False{}
    case O.Lasting{}:
      True{}

def repeat_safe(p: O.Policy, again: Nat) -> Bool:
  match p:
    case O.Never{}:
      False{}
    case O.Safe{}:
      True{}
    case O.Keyed{d, cap}:
      Bool.and(lasting(d), Nat.is_lt(again, cap))

def verdict_spec(l: O.Life, s: O.Seen, m: O.Mode, p: O.Policy) -> O.Verdict:
  match l:
    case O.Absent{}:
      O.Skip{}
    case O.Pending{}:
      match m:
        case O.Resume{}:
          O.Launch{}
        case O.Stop{}:
          O.Abandon{}
    case O.Running{again}:
      match s m p:
        case O.Landed{} x y:
          O.Adopt{}
        case O.Clean{} O.Resume{} y:
          O.Launch{}
        case O.Clean{} O.Stop{} y:
          O.Abandon{}
        case O.Dark{} O.Stop{} y:
          O.Interrupt{}
        case O.Dark{} O.Resume{} O.Never{}:
          O.Interrupt{}
        case O.Dark{} O.Resume{} O.Safe{}:
          O.Launch{}
        case O.Dark{} O.Resume{} O.Keyed{d, cap}:
          more_spec(Bool.and(lasting(d), Nat.is_lt(again, cap)))
    case O.Ran{}:
      O.Settled{}
    case O.Unsure{}:
      O.Settled{}
    case O.Void{}:
      O.Settled{}

type Ev is Data:
  Mean{}
  Tick{m: O.Mode, look: Bool}
  Land{}
  End{}
  Crash{}

type World is Data:
  Wd{l: O.Life, live: Bool, hit: Bool, launches: Nat, lands: Nat, ends: Nat, late: Nat}

def w0() -> World:
  Wd{O.Absent{}, False{}, False{}, 0n, 0n, 0n, 0n}

def seen.truth(lands: Nat) -> O.Seen:
  match lands:
    case 0n:
      O.Clean{}
    case 1n+k:
      O.Landed{}

def seen(look: Bool, lands: Nat) -> O.Seen:
  match look:
    case True{}:
      seen.truth(lands)
    case False{}:
      O.Dark{}

def settled(l: O.Life) -> Bool:
  match l:
    case O.Absent{}:
      False{}
    case O.Pending{}:
      False{}
    case O.Running{again}:
      False{}
    case O.Ran{}:
      True{}
    case O.Unsure{}:
      True{}
    case O.Void{}:
      True{}

def late_add(ended: Bool, late: Nat) -> Nat:
  match ended:
    case True{}:
      1n+late
    case False{}:
      late

def dim.ev(e: Ev) -> Ev:
  match e:
    case Mean{}:
      Mean{}
    case Tick{m, look}:
      Tick{m, False{}}
    case Land{}:
      Land{}
    case End{}:
      End{}
    case Crash{}:
      Crash{}

def dim(es: List<&2, Ev>) -> List<&2, Ev>:
  match es:
    case Nil{}:
      Nil{}
    case Con{e, t}:
      dim.ev(e) <> dim(t)

def life(w: World) -> O.Life:
  match w:
    case Wd{l, live, hit, n, k, e, x}:
      l

def launches(w: World) -> Nat:
  match w:
    case Wd{l, live, hit, n, k, e, x}:
      n

def lands(w: World) -> Nat:
  match w:
    case Wd{l, live, hit, n, k, e, x}:
      k

def ends(w: World) -> Nat:
  match w:
    case Wd{l, live, hit, n, k, e, x}:
      e

def late(w: World) -> Nat:
  match w:
    case Wd{l, live, hit, n, k, e, x}:
      x

def is_ran(l: O.Life) -> Bool:
  match l:
    case O.Absent{}:
      False{}
    case O.Pending{}:
      False{}
    case O.Running{again}:
      False{}
    case O.Ran{}:
      True{}
    case O.Unsure{}:
      False{}
    case O.Void{}:
      False{}

def is_void(l: O.Life) -> Bool:
  match l:
    case O.Absent{}:
      False{}
    case O.Pending{}:
      False{}
    case O.Running{again}:
      False{}
    case O.Ran{}:
      False{}
    case O.Unsure{}:
      False{}
    case O.Void{}:
      True{}

def told.verdict(v: O.Verdict) -> Nat:
  match v:
    case O.Skip{}:
      0n
    case O.Launch{}:
      0n
    case O.Adopt{}:
      0n
    case O.Interrupt{}:
      1n
    case O.Abandon{}:
      0n
    case O.Settled{}:
      0n

def told(live: Bool, v: O.Verdict) -> Nat:
  match live:
    case True{}:
      0n
    case False{}:
      told.verdict(v)

def told_spec(l: O.Life) -> Nat:
  match l:
    case O.Absent{}:
      0n
    case O.Pending{}:
      0n
    case O.Running{again}:
      0n
    case O.Ran{}:
      0n
    case O.Unsure{}:
      1n
    case O.Void{}:
      0n
