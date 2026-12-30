import Base

type Ev is Data:
  RunStart{}
  RunEnd{}
  Queue{}
  Drain{}
  CompactStart{}
  CompactEnd{}
  Gone{g: Nat}
  Back{}

type Work is Data:
  Idle{}
  Ongoing{}

type Exit is Data:
  Shut{}
  Handover{}

type Out is Data:
  Out{exit: Exit, work: Work, busy: Bool, aborted: Bool}

type W is Data:
  W{run: Bool, queued: Nat, compacting: Bool, absent: Nat}

type St is Data:
  Live{w: W}
  Exited{d: Out}

def W.empty() -> W:
  W{False{}, 0n, False{}, 0n}

def work.put(b: Bool) -> Work:
  match b:
    case True{}:
      Ongoing{}
    case False{}:
      Idle{}

def queued_any(n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+p:
      True{}

def W.work(w: W) -> Work:
  match w:
    case W{r, q, c, a}:
      work.put(Bool.or(r, Bool.or(c, queued_any(q))))

def exit_due(+window: Nat, +absent: Nat, work: Work) -> Bool:
  match work:
    case Idle{}:
      Nat.is_le(window, absent)
    case Ongoing{}:
      Nat.is_le(window, Nat.sub(absent, window))

def exit_due.at(window: Maybe<&2, Nat>, +absent: Nat, work: Work) -> Bool:
  match window:
    case None{}:
      False{}
    case Some{w}:
      exit_due(w, absent, work)

def orphan_exit(work: Work) -> Exit:
  match work:
    case Idle{}:
      Shut{}
    case Ongoing{}:
      Handover{}

def work.is_ongoing(work: Work) -> Bool:
  match work:
    case Idle{}:
      False{}
    case Ongoing{}:
      True{}

def exit.done(e: Exit, +work: Work) -> Out:
  match e:
    case Shut{}:
      Out{Shut{}, work, False{}, work.is_ongoing(work)}
    case Handover{}:
      Out{Handover{}, work, True{}, False{}}

def check.put(due: Bool, +w: W) -> St:
  match due:
    case True{}:
      Exited{exit.done(orphan_exit(W.work(w)), W.work(w))}
    case False{}:
      Live{w}

def check(+window: Nat, +w: W) -> St:
  match w:
    case W{r, q, c, +a}:
      check.put(exit_due(window, a, W.work(W{r, q, c, a})), W{r, q, c, a})

def dec(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+p:
      p

def apply(w: W, e: Ev) -> W:
  match w:
    case W{r, q, c, a}:
      match e:
        case RunStart{}:
          W{True{}, q, c, a}
        case RunEnd{}:
          W{False{}, q, c, a}
        case Queue{}:
          W{r, 1n+q, c, a}
        case Drain{}:
          W{r, dec(q), c, a}
        case CompactStart{}:
          W{r, q, True{}, a}
        case CompactEnd{}:
          W{r, q, False{}, a}
        case Gone{g}:
          W{r, q, c, Nat.add(g, a)}
        case Back{}:
          W{r, q, c, 0n}

def step(+window: Nat, s: St, e: Ev) -> St:
  match s:
    case Live{w}:
      check(window, apply(w, e))
    case Exited{d}:
      Exited{d}

def go(+window: Nat, evs: List<&2, Ev>, s: St) -> St:
  match evs:
    case Nil{}:
      s
    case e <> rest:
      go(window, rest, step(window, s, e))

def run(+window: Nat, evs: List<&2, Ev>) -> St:
  go(window, evs, Live{W.empty()})

def Sound(s: St) -> Type:
  match s:
    case Live{w}:
      Unit
    case Exited{d}:
      match d:
        case Out{e, work, busy, aborted}:
          ({aborted == False{} : Bool} & {busy == work.is_ongoing(work) : Bool})
