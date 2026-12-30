import Base

type Policy is Data:
  FailFast{}
  AllSettled{}

type Res is Data:
  RCompleted{}
  RFailed{}
  RAborted{}
  ROrphaned{}
  RFaulted{}

type Outcome is Data:
  Outcome{res: Res, h: Nat}

type St is Data:
  Pending{cp: Nat}
  Running{cp: Nat}
  Waiting{cp: Nat, policy: Policy}
  Completing{out: Outcome}
  Terminal{out: Outcome}

type Next is Data:
  NRun{cp: Nat}
  NWait{cp: Nat, policy: Policy}
  NEnd{out: Outcome}

type Ev is Data:
  Reserve{}
  Commit{next: Next, holds: Bool}
  Requeue{}
  Settle{out: Outcome, holds: Bool}
  Finalize{holds: Bool}

type Why is Data:
  Ended{}
  Held{}
  NotRunning{}
  NotHeld{}

type Mark is Data:
  Clear{}
  Restart{}
  Request{}

type Row is Data:
  Row{live: Bool, background: Bool, mark: Mark}

def decided(o: Outcome, holds: Bool) -> Result<&2, &2, Why, St>:
  match holds:
    case True{}:
      Done{Completing{o}}
    case False{}:
      Done{Terminal{o}}

def commit(n: Next, holds: Bool) -> Result<&2, &2, Why, St>:
  match n:
    case NRun{c}:
      Done{Running{c}}
    case NWait{c, p}:
      Done{Waiting{c, p}}
    case NEnd{o}:
      decided(o, holds)

def step.live(e: Ev, c: Nat, r: Bool) -> Result<&2, &2, Why, St>:
  match e:
    case Reserve{}:
      Done{Running{c}}
    case Commit{n, h}:
      match r:
        case True{}:
          commit(n, h)
        case False{}:
          Fail{NotRunning{}}
    case Requeue{}:
      match r:
        case True{}:
          Done{Pending{c}}
        case False{}:
          Fail{NotRunning{}}
    case Settle{o, h}:
      decided(o, h)
    case Finalize{h}:
      Fail{NotHeld{}}

def step.waiting(e: Ev, c: Nat, -p: Policy) -> Result<&2, &2, Why, St>:
  match e:
    case Reserve{}:
      Done{Running{c}}
    case Commit{n, h}:
      Fail{NotRunning{}}
    case Requeue{}:
      Fail{NotRunning{}}
    case Settle{o, h}:
      decided(o, h)
    case Finalize{h}:
      Fail{NotHeld{}}

def step.held(e: Ev, o: Outcome) -> Result<&2, &2, Why, St>:
  match e:
    case Reserve{}:
      Fail{Held{}}
    case Commit{n, h}:
      Fail{Held{}}
    case Requeue{}:
      Fail{Held{}}
    case Settle{q, h}:
      Fail{Held{}}
    case Finalize{h}:
      decided(o, h)

def step(s: St, e: Ev) -> Result<&2, &2, Why, St>:
  match s:
    case Pending{c}:
      step.live(e, c, False{})
    case Running{c}:
      step.live(e, c, True{})
    case Waiting{c, p}:
      step.waiting(e, c, p)
    case Completing{o}:
      step.held(e, o)
    case Terminal{o}:
      Fail{Ended{}}

def fail_fast(p: Policy) -> Bool:
  match p:
    case FailFast{}:
      True{}
    case AllSettled{}:
      False{}

def resume(s: St) -> St & Bool:
  match s:
    case Pending{c}:
      (Pending{c}, False{})
    case Running{c}:
      (Pending{c}, False{})
    case Waiting{c, +p}:
      (Waiting{c, p}, fail_fast(p))
    case Completing{o}:
      (Completing{o}, False{})
    case Terminal{o}:
      (Terminal{o}, False{})

def any(xs: List<&2, Bool>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case True{}:
          True{}
        case False{}:
          any(t)

def keep_all(xs: List<&2, Bool>) -> List<&2, Bool>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      False{} <> keep_all(t)

def abort_others(live: List<&2, Bool>, failed: List<&2, Bool>) -> List<&2, Bool>:
  match live:
    case Nil{}:
      Nil{}
    case l <> t:
      match failed:
        case Nil{}:
          l <> abort_others(t, Nil{})
        case f <> u:
          Bool.and(l, Bool.not(f)) <> abort_others(t, u)

def join.marks(p: Policy, hit: Bool, +live: List<&2, Bool>, failed: List<&2, Bool>) -> List<&2, Bool>:
  match p:
    case FailFast{}:
      match hit:
        case True{}:
          abort_others(live, failed)
        case False{}:
          keep_all(live)
    case AllSettled{}:
      keep_all(live)

def join(p: Policy, +live: List<&2, Bool>, +failed: List<&2, Bool>) -> Bool & List<&2, Bool>:
  (Bool.not(any(live)), join.marks(p, any(failed), live, failed))

def merge(a: Mark, b: Mark) -> Mark:
  match a:
    case Clear{}:
      b
    case Restart{}:
      match b:
        case Clear{}:
          Restart{}
        case Restart{}:
          Restart{}
        case Request{}:
          Request{}
    case Request{}:
      Request{}

def res_failed(r: Res) -> Bool:
  match r:
    case RCompleted{}:
      False{}
    case RFailed{}:
      True{}
    case RAborted{}:
      True{}
    case ROrphaned{}:
      True{}
    case RFaulted{}:
      True{}

def out_failed(o: Outcome) -> Bool:
  match o:
    case Outcome{r, h}:
      res_failed(r)

def failed(s: St) -> Bool:
  match s:
    case Pending{c}:
      False{}
    case Running{c}:
      False{}
    case Waiting{c, p}:
      False{}
    case Completing{o}:
      out_failed(o)
    case Terminal{o}:
      out_failed(o)

def live(s: St) -> Bool:
  match s:
    case Pending{c}:
      True{}
    case Running{c}:
      True{}
    case Waiting{c, p}:
      True{}
    case Completing{o}:
      True{}
    case Terminal{o}:
      False{}

def marked(m: Mark) -> Bool:
  match m:
    case Clear{}:
      False{}
    case Restart{}:
      True{}
    case Request{}:
      True{}

def intent(+s: St, m: Mark) -> Bool:
  Bool.and(live(s), Bool.or(marked(m), failed(s)))

def reason.restart(f: Bool) -> Mark:
  match f:
    case True{}:
      Request{}
    case False{}:
      Restart{}

def reason(+s: St, m: Mark) -> Mark:
  match m:
    case Clear{}:
      Request{}
    case Restart{}:
      reason.restart(failed(s))
    case Request{}:
      Request{}

def cascade.pick(hit: Bool, m: Mark, by: Mark) -> Mark:
  match hit:
    case True{}:
      merge(m, by)
    case False{}:
      m

def cascade.row(go: Bool, +by: Mark, r: Row) -> Mark:
  match r:
    case Row{l, b, m}:
      cascade.pick(Bool.and(go, Bool.and(l, Bool.not(b))), m, by)

def cascade.rows(+go: Bool, +by: Mark, rs: List<&2, Row>) -> List<&2, Mark>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      cascade.row(go, by, r) <> cascade.rows(go, by, t)

def cascade(+s: St, +m: Mark, rs: List<&2, Row>) -> List<&2, Mark>:
  cascade.rows(intent(s, m), reason(s, m), rs)
