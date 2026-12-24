import Base

type Act is Data:
  FetchUv{hashed: Bool}
  FetchPython{hashed: Bool}
  MakeEnv{}
  Run{}

def plan.env(env: Bool) -> List<&2, Act>:
  match env:
    case True{}:
      [Run{}]
    case False{}:
      [MakeEnv{}, Run{}]

def plan.python(python: Bool, rest: List<&2, Act>) -> List<&2, Act>:
  match python:
    case True{}:
      rest
    case False{}:
      FetchPython{True{}} <> rest

def plan.uv(uv: Bool, rest: List<&2, Act>) -> List<&2, Act>:
  match uv:
    case True{}:
      rest
    case False{}:
      FetchUv{True{}} <> rest

def plan(uv: Bool, python: Bool, env: Bool) -> List<&2, Act>:
  plan.uv(uv, plan.python(python, plan.env(env)))

def acts.fetching(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case FetchUv{h} <> rest:
      True{}
    case FetchPython{h} <> rest:
      True{}
    case MakeEnv{} <> rest:
      acts.fetching(rest)
    case Run{} <> rest:
      acts.fetching(rest)

def acts.fetches_uv(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case FetchUv{h} <> rest:
      True{}
    case FetchPython{h} <> rest:
      acts.fetches_uv(rest)
    case MakeEnv{} <> rest:
      acts.fetches_uv(rest)
    case Run{} <> rest:
      acts.fetches_uv(rest)

def acts.fetches_python(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case FetchUv{h} <> rest:
      acts.fetches_python(rest)
    case FetchPython{h} <> rest:
      True{}
    case MakeEnv{} <> rest:
      acts.fetches_python(rest)
    case Run{} <> rest:
      acts.fetches_python(rest)

def acts.makes_env(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case FetchUv{h} <> rest:
      acts.makes_env(rest)
    case FetchPython{h} <> rest:
      acts.makes_env(rest)
    case MakeEnv{} <> rest:
      True{}
    case Run{} <> rest:
      acts.makes_env(rest)

def acts.verified(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case FetchUv{h} <> rest:
      Bool.and(h, acts.verified(rest))
    case FetchPython{h} <> rest:
      Bool.and(h, acts.verified(rest))
    case MakeEnv{} <> rest:
      acts.verified(rest)
    case Run{} <> rest:
      acts.verified(rest)

def acts.ready(xs: List<&2, Act>, +uv: Bool, +python: Bool, +env: Bool) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case FetchUv{h} <> rest:
      acts.ready(rest, True{}, python, env)
    case FetchPython{h} <> rest:
      Bool.and(uv, acts.ready(rest, uv, True{}, env))
    case MakeEnv{} <> rest:
      Bool.and(Bool.and(uv, python), acts.ready(rest, uv, python, True{}))
    case Run{} <> rest:
      Bool.and(Bool.and(python, env), acts.ready(rest, uv, python, env))

def acts.none(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      False{}

def acts.ends_started(xs: List<&2, Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case FetchUv{h} <> rest:
      acts.ends_started(rest)
    case FetchPython{h} <> rest:
      acts.ends_started(rest)
    case MakeEnv{} <> rest:
      acts.ends_started(rest)
    case Run{} <> rest:
      acts.none(rest)

type Kernel is Data:
  Up{}
  Missing{}

def start.ran(ok: Bool) -> Kernel:
  match ok:
    case True{}:
      Up{}
    case False{}:
      Missing{}

def start.all(all: Bool, ok: Bool) -> Kernel:
  match all:
    case True{}:
      Up{}
    case False{}:
      start.ran(ok)

def start(uv: Bool, python: Bool, env: Bool, ok: Bool) -> Kernel:
  start.all(Bool.and(uv, Bool.and(python, env)), ok)

type Call is Data:
  Python{}
  Other{n: Nat}

type Answer is Data:
  Ran{}
  NamesFailed{}

def answer(t: Call, k: Kernel) -> Answer:
  match t:
    case Python{}:
      match k:
        case Up{}:
          Ran{}
        case Missing{}:
          NamesFailed{}
    case Other{n}:
      Ran{}

type Owner is Data:
  Alive{}
  Dead{}

type FileKind is Data:
  Cand{}
  Aside{}
  Foreign{}

type Left is Data:
  Left{kind: FileKind, owner: Owner}

type Lock is Data:
  Free{}
  Live{}
  Gone{}

type End is Data:
  Got{}
  Busy{}
  Freed{}
  Crash{}

def attempt(l: Lock) -> End:
  match l:
    case Free{}:
      Got{}
    case Live{}:
      Busy{}
    case Gone{}:
      Freed{}

type Seen is Data:
  Linked{}
  Vanished{}
  Owner{alive: Bool}
  NoOwner{age: Maybe<&2, Nat>}

def stale_ms() -> Nat:
  30000n

def lock.past(old: Bool) -> Lock:
  match old:
    case True{}:
      Gone{}
    case False{}:
      Live{}

def lock.age(m: Maybe<&2, Nat>) -> Lock:
  match m:
    case None{}:
      Live{}
    case Some{a}:
      lock.past(Nat.is_lt(stale_ms(), a))

def lock.of(s: Seen) -> Lock:
  match s:
    case Linked{}:
      Free{}
    case Vanished{}:
      Gone{}
    case Owner{alive}:
      match alive:
        case True{}:
          Live{}
        case False{}:
          Gone{}
    case NoOwner{age}:
      lock.age(age)

def own_left(e: End) -> Nat:
  match e:
    case Got{}:
      0n
    case Busy{}:
      0n
    case Freed{}:
      0n
    case Crash{}:
      1n

def keep(l: Left) -> Bool:
  match l:
    case Left{Cand{}, Alive{}}:
      True{}
    case Left{Cand{}, Dead{}}:
      False{}
    case Left{Aside{}, Alive{}}:
      True{}
    case Left{Aside{}, Dead{}}:
      False{}
    case Left{Foreign{}, o}:
      True{}

def keep.cons(b: Bool, l: Left, xs: List<&2, Left>) -> List<&2, Left>:
  match b:
    case True{}:
      l <> xs
    case False{}:
      xs

def sweep(ls: List<&2, Left>) -> List<&2, Left>:
  match ls:
    case Nil{}:
      Nil{}
    case +l <> rest:
      keep.cons(keep(l), l, sweep(rest))

def dead(l: Left) -> Nat:
  match l:
    case Left{Cand{}, Alive{}}:
      0n
    case Left{Cand{}, Dead{}}:
      1n
    case Left{Aside{}, Alive{}}:
      0n
    case Left{Aside{}, Dead{}}:
      1n
    case Left{Foreign{}, o}:
      0n

def lefts.dead(ls: List<&2, Left>) -> Nat:
  match ls:
    case Nil{}:
      0n
    case +l <> rest:
      Nat.add(dead(l), lefts.dead(rest))

def live(l: Left) -> Nat:
  match l:
    case Left{Cand{}, Alive{}}:
      1n
    case Left{Cand{}, Dead{}}:
      0n
    case Left{Aside{}, Alive{}}:
      1n
    case Left{Aside{}, Dead{}}:
      0n
    case Left{Foreign{}, o}:
      1n

def lefts.live(ls: List<&2, Left>) -> Nat:
  match ls:
    case Nil{}:
      0n
    case +l <> rest:
      Nat.add(live(l), lefts.live(rest))

type Ask is Data:
  AskPlan{uv: Bool, python: Bool, env: Bool}
  AskSweep{files: List<&2, Left>}
  AskLock{seen: Seen}

def keeps(ls: List<&2, Left>) -> List<&2, Bool>:
  match ls:
    case Nil{}:
      Nil{}
    case +l <> rest:
      keep(l) <> keeps(rest)
