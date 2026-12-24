import Base

type Cfg is Data:
  Cfg{cap: Nat, polls: Nat, retries: Nat, notes: Nat}

def Cfg.cap(c: Cfg) -> Nat:
  match c:
    case Cfg{cap, polls, retries, notes}:
      cap

def Cfg.polls(c: Cfg) -> Nat:
  match c:
    case Cfg{cap, polls, retries, notes}:
      polls

def Cfg.retries(c: Cfg) -> Nat:
  match c:
    case Cfg{cap, polls, retries, notes}:
      retries

def Cfg.notes(c: Cfg) -> Nat:
  match c:
    case Cfg{cap, polls, retries, notes}:
      notes

type Why is Data:
  Model{}
  Polls{}
  Rounds{}

type Ph is Data:
  Prepare{}
  Call{}
  Compact{over: Bool}
  Tools{}
  Answered{}
  Aborted{}
  Failed{why: Why}

type Reply is Data:
  Plain{}
  Calls{}
  Deferred{}
  Error{retryable: Bool, noted: Bool}
  Overflow{cut: Bool}

type Ended is Data:
  Ended{text: Bool, calls: Bool}

def Ended.text(text: Bool) -> Reply:
  match text:
    case True{}:
      Plain{}
    case False{}:
      Error{False{}, True{}}

def Ended.pick(calls: Bool, text: Bool) -> Reply:
  match calls:
    case True{}:
      Calls{}
    case False{}:
      Ended.text(text)

def Ended.reply(m: Ended) -> Reply:
  match m:
    case Ended{text, calls}:
      Ended.pick(calls, text)

type Got is Data:
  Built{}
  Kept{}
  Broke{}

type Fin is Data:
  Goes{}
  Stops{}
  Resets{}

type Ev is Data:
  Abort{}
  Go{reply: Reply, fin: Fin, got: Got}

type St is Data:
  St{ph: Ph, r: Nat, c: Nat, a: Nat, n: Nat, p: Nat}

def St.ph(s: St) -> Ph:
  match s:
    case St{ph, r, c, a, n, p}:
      ph

def St.r(s: St) -> Nat:
  match s:
    case St{ph, r, c, a, n, p}:
      r

def St.c(s: St) -> Nat:
  match s:
    case St{ph, r, c, a, n, p}:
      c

def St.a(s: St) -> Nat:
  match s:
    case St{ph, r, c, a, n, p}:
      a

def St.n(s: St) -> Nat:
  match s:
    case St{ph, r, c, a, n, p}:
      n

def St.p(s: St) -> Nat:
  match s:
    case St{ph, r, c, a, n, p}:
      p

def init(+cfg: Cfg) -> St:
  St{Prepare{}, Nat.sub(Cfg.cap(cfg), 1n), 1n, Cfg.retries(cfg), Cfg.notes(cfg), Cfg.polls(cfg)}

def Ph.done(ph: Ph) -> Bool:
  match ph:
    case Prepare{}:
      False{}
    case Call{}:
      False{}
    case Compact{over}:
      False{}
    case Tools{}:
      False{}
    case Answered{}:
      True{}
    case Aborted{}:
      True{}
    case Failed{why}:
      True{}

def done(s: St) -> Bool:
  Ph.done(St.ph(s))

def Ph.failed(ph: Ph) -> Bool:
  match ph:
    case Prepare{}:
      False{}
    case Call{}:
      False{}
    case Compact{over}:
      False{}
    case Tools{}:
      False{}
    case Answered{}:
      False{}
    case Aborted{}:
      False{}
    case Failed{why}:
      True{}

def failed(s: St) -> Bool:
  Ph.failed(St.ph(s))

def Why.capped(w: Why) -> Bool:
  match w:
    case Model{}:
      False{}
    case Polls{}:
      False{}
    case Rounds{}:
      True{}

def Ph.capped(ph: Ph) -> Bool:
  match ph:
    case Prepare{}:
      False{}
    case Call{}:
      False{}
    case Compact{over}:
      False{}
    case Tools{}:
      False{}
    case Answered{}:
      False{}
    case Aborted{}:
      False{}
    case Failed{why}:
      Why.capped(why)

def capped(s: St) -> Bool:
  Ph.capped(St.ph(s))

def Why.polled(w: Why) -> Bool:
  match w:
    case Model{}:
      False{}
    case Polls{}:
      True{}
    case Rounds{}:
      False{}

def Ph.polled(ph: Ph) -> Bool:
  match ph:
    case Prepare{}:
      False{}
    case Call{}:
      False{}
    case Compact{over}:
      False{}
    case Tools{}:
      False{}
    case Answered{}:
      False{}
    case Aborted{}:
      False{}
    case Failed{why}:
      Why.polled(why)

def polled(s: St) -> Bool:
  Ph.polled(St.ph(s))
