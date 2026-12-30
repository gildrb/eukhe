import Base

type Tgt is Data:
  Runs{}
  Unread{}
  Read{}

type Pick is Data:
  Waits{}
  Takes{i: Nat}
  NoWork{}
  Capped{}
  Stopped{}

type Route is Data:
  ToWaiter{}
  ToNotice{}

def settled(+named: Bool, t: Tgt) -> Bool:
  match t:
    case Runs{}:
      False{}
    case Unread{}:
      True{}
    case Read{}:
      named

def first.pick(here: Bool, i: Nat, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match here:
    case True{}:
      Some{i}
    case False{}:
      later

def first(ts: List<&2, Tgt>, +named: Bool, +i: Nat) -> Maybe<&2, Nat>:
  match ts:
    case Nil{}:
      None{}
    case Con{t, rest}:
      first.pick(settled(named, t), i, first(rest, named, 1n+i))

def live(ts: List<&2, Tgt>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case Con{t, rest}:
      match t:
        case Runs{}:
          True{}
        case Unread{}:
          live(rest)
        case Read{}:
          live(rest)

def poll.open(cancel: Bool, late: Bool) -> Pick:
  match cancel:
    case True{}:
      Stopped{}
    case False{}:
      match late:
        case True{}:
          Capped{}
        case False{}:
          Waits{}

def poll.none(running: Bool, cancel: Bool, late: Bool) -> Pick:
  match running:
    case True{}:
      poll.open(cancel, late)
    case False{}:
      NoWork{}

def poll.found(f: Maybe<&2, Nat>, running: Bool, cancel: Bool, late: Bool) -> Pick:
  match f:
    case Some{i}:
      Takes{i}
    case None{}:
      poll.none(running, cancel, late)

def poll(+named: Bool, cancel: Bool, late: Bool, +ts: List<&2, Tgt>) -> Pick:
  poll.found(first(ts, named, 0n), live(ts), cancel, late)

def route(watched: Bool, wake: Bool) -> Route:
  match watched:
    case True{}:
      ToWaiter{}
    case False{}:
      match wake:
        case True{}:
          ToNotice{}
        case False{}:
          ToWaiter{}

def cap() -> Nat:
  1800n

def timeout(asked: Maybe<&2, Nat>) -> Nat:
  match asked:
    case None{}:
      cap()
    case Some{t}:
      Nat.min(t, cap())

type Ev is Data:
  Watch{}
  Unwatch{}
  Settles{}
  Taken{}

type Phase is Data:
  Live{}
  Kept{}
  Sent{}

type D is Data:
  D{watchers: Nat, phase: Phase}

type Out is Data:
  Out{d: D, k: Nat}

def Out.d(o: Out) -> D:
  match o:
    case Out{d, k}:
      d

def Out.k(o: Out) -> Nat:
  match o:
    case Out{d, k}:
      k

def unwatch.left(w: Nat) -> Nat:
  match w:
    case 0n:
      0n
    case 1n+p:
      p

def watched(n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+p:
      True{}

def deliver(r: Route, +w: Nat) -> Out:
  match r:
    case ToWaiter{}:
      Out{D{w, Kept{}}, 0n}
    case ToNotice{}:
      Out{D{w, Sent{}}, 1n}

def step.unwatch(+wake: Bool, +w: Nat, p: Phase) -> Out:
  match p:
    case Live{}:
      Out{D{w, Live{}}, 0n}
    case Kept{}:
      deliver(route(watched(w), wake), w)
    case Sent{}:
      Out{D{w, Sent{}}, 0n}

def step.settle(+wake: Bool, +w: Nat, p: Phase) -> Out:
  match p:
    case Live{}:
      deliver(route(watched(w), wake), w)
    case Kept{}:
      Out{D{w, Kept{}}, 0n}
    case Sent{}:
      Out{D{w, Sent{}}, 0n}

def step.take(+w: Nat, p: Phase) -> Out:
  match p:
    case Live{}:
      Out{D{w, Live{}}, 0n}
    case Kept{}:
      Out{D{w, Sent{}}, 1n}
    case Sent{}:
      Out{D{w, Sent{}}, 0n}

def step(+wake: Bool, d: D, e: Ev) -> Out:
  match d:
    case D{w, p}:
      match e:
        case Watch{}:
          Out{D{1n+w, p}, 0n}
        case Unwatch{}:
          step.unwatch(wake, unwatch.left(w), p)
        case Settles{}:
          step.settle(wake, w, p)
        case Taken{}:
          step.take(w, p)

def deliveries(es: List<&2, Ev>, +wake: Bool, d: D) -> Nat:
  match es:
    case Nil{}:
      0n
    case Con{e, rest}:
      +r = step(wake, d, e)
      Nat.add(Out.k(r), deliveries(rest, wake, Out.d(r)))

def fresh() -> D:
  D{0n, Live{}}
