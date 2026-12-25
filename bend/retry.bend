import Base

type Cause is Data:
  Refusal{}
  Safety{}
  PaymentRequired{}
  Overloaded{}
  RateLimit{}
  ServerError{}
  Auth{}
  Permission{}
  InvalidRequest{}
  MalformedResponse{}
  StreamDrop{}
  StreamStalled{}
  StreamRepeating{}
  Unknown{}

type Class is Data:
  Transient{}
  Permanent{}
  Unsure{}

def Cause.class(k: Cause) -> Class:
  match k:
    case Refusal{}:
      Permanent{}
    case Safety{}:
      Permanent{}
    case PaymentRequired{}:
      Permanent{}
    case Overloaded{}:
      Transient{}
    case RateLimit{}:
      Transient{}
    case ServerError{}:
      Transient{}
    case Auth{}:
      Permanent{}
    case Permission{}:
      Permanent{}
    case InvalidRequest{}:
      Permanent{}
    case MalformedResponse{}:
      Permanent{}
    case StreamDrop{}:
      Transient{}
    case StreamStalled{}:
      Transient{}
    case StreamRepeating{}:
      Transient{}
    case Unknown{}:
      Unsure{}

def Cause.known(k: Cause) -> Bool:
  match k:
    case Unknown{}:
      False{}
    case Refusal{}:
      True{}
    case Safety{}:
      True{}
    case PaymentRequired{}:
      True{}
    case Overloaded{}:
      True{}
    case RateLimit{}:
      True{}
    case ServerError{}:
      True{}
    case Auth{}:
      True{}
    case Permission{}:
      True{}
    case InvalidRequest{}:
      True{}
    case MalformedResponse{}:
      True{}
    case StreamDrop{}:
      True{}
    case StreamStalled{}:
      True{}
    case StreamRepeating{}:
      True{}

type Facts is Data:
  Facts{parked: Bool, limit: Bool, status: Maybe<&2, Nat>, kind: Maybe<&2, Cause>, text: Bool}

def status.listed(+s: Nat) -> Bool:
  Bool.or(Nat.is_eq(s, 408n), Bool.or(Nat.is_eq(s, 409n), Nat.is_eq(s, 429n)))

def status.ok.go(lt: Bool, +s: Nat) -> Bool:
  match lt:
    case True{}:
      status.listed(s)
    case False{}:
      True{}

def status.ok(+s: Nat) -> Bool:
  status.ok.go(Nat.is_lt(s, 500n), s)

def by_class(c: Class, text: Bool) -> Bool:
  match c:
    case Transient{}:
      True{}
    case Permanent{}:
      False{}
    case Unsure{}:
      text

def by_kind(kind: Maybe<&2, Cause>, text: Bool) -> Bool:
  match kind:
    case Some{k}:
      by_class(Cause.class(k), text)
    case None{}:
      text

def by_status(status: Maybe<&2, Nat>, kind: Maybe<&2, Cause>, text: Bool) -> Bool:
  match status:
    case Some{s}:
      status.ok(s)
    case None{}:
      by_kind(kind, text)

def by_facts(parked: Bool, limit: Bool, status: Maybe<&2, Nat>, kind: Maybe<&2, Cause>, text: Bool) -> Bool:
  match parked limit:
    case True{} l:
      False{}
    case False{} True{}:
      False{}
    case False{} False{}:
      by_status(status, kind, text)

def retryable(f: Facts) -> Bool:
  match f:
    case Facts{parked, limit, status, kind, text}:
      by_facts(parked, limit, status, kind, text)

type Delay is Data:
  After{ms: Nat}
  Refused{server: Nat, cap: Nat}

def wait.server(over: Bool, +jitter: Nat, +s: Nat, +cap: Nat) -> Delay:
  match over:
    case True{}:
      Refused{s, cap}
    case False{}:
      After{Nat.max(jitter, s)}

def wait(+jitter: Nat, server: Maybe<&2, Nat>, +cap: Nat) -> Delay:
  match server:
    case Some{+s}:
      wait.server(Bool.and(Nat.is_gt(cap, 0n), Nat.is_gt(s, cap)), jitter, s, cap)
    case None{}:
      After{jitter}

def Delay.respects(w: Delay, +s: Nat) -> Bool:
  match w:
    case After{ms}:
      Nat.is_ge(ms, s)
    case Refused{server, cap}:
      True{}

def double.halt(+b: Nat, +cap: Nat) -> Bool:
  Bool.or(Nat.is_eq(b, 0n), Nat.is_gt(b, Nat.sub(cap, b)))

def double.stop(b: Nat, +cap: Nat) -> Nat:
  match b:
    case 0n:
      0n
    case 1n+p:
      cap

def double.go(k: Nat, halt: Bool, +b: Nat, +cap: Nat) -> Nat:
  match k halt:
    case 0n h:
      Nat.min(b, cap)
    case 1n+j True{}:
      double.stop(b, cap)
    case 1n+j False{}:
      +d = Nat.add(b, b)
      double.go(j, double.halt(d, cap), d, cap)

def double(k: Nat, +b: Nat, +cap: Nat) -> Nat:
  double.go(k, double.halt(b, cap), b, cap)

def jitter.step(+base: Nat, attempt: Nat, +cap: Nat) -> Nat:
  double(Nat.sub(attempt, 1n), base, cap)

def jitter.draw(step: Nat, +draw: Nat) -> Nat:
  match step:
    case 0n:
      0n
    case 1n+p:
      Nat.mod(draw, 1n+p)

def retry_wait(+base: Nat, attempt: Nat, +cap: Nat, +draw: Nat, server: Maybe<&2, Nat>) -> Delay:
  wait(jitter.draw(jitter.step(base, attempt, cap), draw), server, cap)

type Tried is Data:
  Tried{at: Nat, wait: Maybe<&2, Nat>}

def Tried.at(t: Tried) -> Nat:
  match t:
    case Tried{at, wait}:
      at

type Policy is Data:
  Policy{switches: Nat, base: Nat, max: Nat}

def Policy.switches(p: Policy) -> Nat:
  match p:
    case Policy{switches, base, max}:
      switches

def Policy.base(p: Policy) -> Nat:
  match p:
    case Policy{switches, base, max}:
      base

def Policy.max(p: Policy) -> Nat:
  match p:
    case Policy{switches, base, max}:
      max

type Switch is Data:
  Switch{to: Nat, delay: Nat}

def length(ts: List<&2, Tried>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case t <> rest:
      1n+length(rest)

def last.go(ts: List<&2, Tried>, +t: Tried) -> Tried:
  match ts:
    case Nil{}:
      t
    case u <> rest:
      last.go(rest, u)

def last(ts: List<&2, Tried>) -> Maybe<&2, Tried>:
  match ts:
    case Nil{}:
      None{}
    case t <> rest:
      Some{last.go(rest, t)}

def at_of(m: Maybe<&2, Tried>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{t}:
      Tried.at(t)

def last_at(+ts: List<&2, Tried>) -> Nat:
  at_of(last(ts))

def seen(+at: Nat, ts: List<&2, Tried>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> rest:
      Bool.or(Nat.is_eq(Tried.at(t), at), seen(at, rest))

def server.pick(hit: Bool, w: Maybe<&2, Nat>, +acc: Nat) -> Nat:
  match hit:
    case True{}:
      Maybe.default(&2, Nat, w, 0n)
    case False{}:
      acc

def server.go(+at: Nat, ts: List<&2, Tried>, +acc: Nat) -> Nat:
  match ts:
    case Nil{}:
      acc
    case t <> rest:
      match t:
        case Tried{a, w}:
          server.go(at, rest, server.pick(Nat.is_eq(a, at), w, acc))

def server(+at: Nat, +ts: List<&2, Tried>) -> Nat:
  server.go(at, ts, 0n)

def upto(k: Nat, +a: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      Nil{}
    case 1n+j:
      a <> upto(j, 1n+a)

def seen_run(k: Nat, hit: Bool, +a: Nat, +ts: List<&2, Tried>) -> Bool:
  match k hit:
    case 0n h:
      True{}
    case 1n+j False{}:
      False{}
    case 1n+j True{}:
      seen_run(j, seen(1n+a, ts), 1n+a, ts)

def all_seen(+len: Nat, +ts: List<&2, Tried>) -> Bool:
  seen_run(len, seen(0n, ts), 0n, ts)

def order(+last: Nat, +len: Nat) -> List<&2, Nat>:
  List.append(&2, Nat, upto(Nat.sub(len, 1n+last), 1n+last), upto(Nat.min(last, len), 0n))

def pick.sel(ok: Bool, +s: Switch, rest: Maybe<&2, Switch>) -> Maybe<&2, Switch>:
  match ok:
    case True{}:
      Some{s}
    case False{}:
      rest

def pick.fresh(xs: List<&2, Nat>, +ts: List<&2, Tried>) -> Maybe<&2, Switch>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      pick.sel(Bool.not(seen(x, ts)), Switch{x, 0n}, pick.fresh(rest, ts))

def fresh_run(k: Nat, hit: Bool, +a: Nat, +ts: List<&2, Tried>) -> Maybe<&2, Switch>:
  match k hit:
    case 0n h:
      None{}
    case 1n+j False{}:
      Some{Switch{a, 0n}}
    case 1n+j True{}:
      fresh_run(j, seen(1n+a, ts), 1n+a, ts)

def fresh.then(m: Maybe<&2, Switch>, +last: Nat, +len: Nat, +ts: List<&2, Tried>) -> Maybe<&2, Switch>:
  match m:
    case Some{s}:
      Some{s}
    case None{}:
      fresh_run(Nat.min(last, len), seen(0n, ts), 0n, ts)

def fresh(+last: Nat, +len: Nat, +ts: List<&2, Tried>) -> Maybe<&2, Switch>:
  fresh.then(fresh_run(Nat.sub(len, 1n+last), seen(1n+last, ts), 1n+last, ts), last, len, ts)

def pick.back(xs: List<&2, Nat>, +ts: List<&2, Tried>, +backoff: Nat, +max: Nat) -> Maybe<&2, Switch>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      +d = Nat.max(backoff, server(x, ts))
      pick.sel(Bool.and(Nat.is_gt(d, 0n), Nat.is_le(d, max)), Switch{x, d}, pick.back(rest, ts, backoff, max))

def backoff(+p: Policy, +len: Nat, +ts: List<&2, Tried>) -> Nat:
  double(Nat.sub(length(ts), len), Policy.base(p), Policy.max(p))

def next.mode(all: Bool, +last: Nat, +len: Nat, +ts: List<&2, Tried>, +p: Policy) -> Maybe<&2, Switch>:
  match all:
    case True{}:
      pick.back(order(last, len), ts, backoff(p, len, ts), Policy.max(p))
    case False{}:
      fresh(last, len, ts)

def next.budget(ok: Bool, +last: Nat, +len: Nat, +ts: List<&2, Tried>, +p: Policy) -> Maybe<&2, Switch>:
  match ok:
    case True{}:
      next.mode(all_seen(len, ts), last, len, ts, p)
    case False{}:
      None{}

def next.last(m: Maybe<&2, Tried>, +len: Nat, +ts: List<&2, Tried>, +p: Policy) -> Maybe<&2, Switch>:
  match m:
    case None{}:
      None{}
    case Some{t}:
      next.budget(Nat.is_le(length(ts), Policy.switches(p)), Tried.at(t), len, ts, p)

def next(+len: Nat, +ts: List<&2, Tried>, +p: Policy) -> Maybe<&2, Switch>:
  next.last(last(ts), len, ts, p)

def Switch.not_last(+m: Maybe<&2, Switch>, +ts: List<&2, Tried>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      match s:
        case Switch{to, delay}:
          Bool.not(Nat.is_eq(to, last_at(ts)))

def Switch.fresh_first(+m: Maybe<&2, Switch>, +len: Nat, +ts: List<&2, Tried>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      match s:
        case Switch{to, delay}:
          Bool.or(Bool.not(seen(to, ts)), all_seen(len, ts))

def Switch.return_waits(+m: Maybe<&2, Switch>, +ts: List<&2, Tried>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      match s:
        case Switch{to, delay}:
          Bool.or(Bool.not(seen(to, ts)), Bool.and(Nat.is_gt(delay, 0n), Nat.is_ge(delay, server(to, ts))))

def Switch.capped(+m: Maybe<&2, Switch>, +max: Nat) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      match s:
        case Switch{to, delay}:
          Nat.is_le(delay, max)

def Switch.within(+m: Maybe<&2, Switch>, +ts: List<&2, Tried>, +p: Policy) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      Nat.is_le(length(ts), Policy.switches(p))

type Got is Data:
  Answer{}
  Later{gap: Nat}
  Broke{retryable: Bool, gap: Nat}

type Job is Data:
  NoJob{}
  Live{failed: Nat, left: Nat}

type Act is Data:
  Send{}
  Poll{}
  Cancel{}
  Settle{}
  Quit{}

type Step is Data:
  Step{act: Act, job: Job}

def live.pending(over: Bool, +left: Nat, +gap: Nat) -> Step:
  match over:
    case True{}:
      Step{Cancel{}, NoJob{}}
    case False{}:
      Step{Poll{}, Live{0n, Nat.sub(left, 1n+gap)}}

def live.failed(again: Bool, +failed: Nat, +left: Nat, +gap: Nat) -> Step:
  match again:
    case True{}:
      Step{Poll{}, Live{1n+failed, Nat.sub(left, 1n+gap)}}
    case False{}:
      Step{Cancel{}, NoJob{}}

def step(+fails: Nat, +budget: Nat, +job: Job, +got: Got) -> Step:
  match job got:
    case NoJob{} Answer{}:
      Step{Settle{}, NoJob{}}
    case NoJob{} Later{gap}:
      live.pending(Nat.is_eq(budget, 0n), budget, gap)
    case NoJob{} Broke{retryable, gap}:
      match retryable:
        case True{}:
          Step{Send{}, NoJob{}}
        case False{}:
          Step{Quit{}, NoJob{}}
    case Live{failed, left} Answer{}:
      Step{Settle{}, NoJob{}}
    case Live{failed, left} Later{gap}:
      live.pending(Nat.is_eq(left, 0n), left, gap)
    case Live{failed, left} Broke{retryable, gap}:
      live.failed(Bool.and(retryable, Bool.and(Nat.is_lt(failed, fails), Nat.is_gt(left, 0n))), failed, left, gap)

def Job.live(j: Job) -> Bool:
  match j:
    case NoJob{}:
      False{}
    case Live{failed, left}:
      True{}

def Job.left(j: Job) -> Nat:
  match j:
    case NoJob{}:
      0n
    case Live{failed, left}:
      left

type Tally is Data:
  Tally{sends: Nat, late: Nat}

def tally.send(a: Act, live: Bool) -> Nat:
  match a live:
    case Send{} True{}:
      1n
    case Send{} False{}:
      0n
    case Poll{} l:
      0n
    case Cancel{} l:
      0n
    case Settle{} l:
      0n
    case Quit{} l:
      0n

def late.at(left: Nat) -> Nat:
  match left:
    case 0n:
      1n
    case 1n+k:
      0n

def tally.late(a: Act, +left: Nat, live: Bool) -> Nat:
  match a live:
    case Poll{} True{}:
      late.at(left)
    case Poll{} False{}:
      0n
    case Send{} l:
      0n
    case Cancel{} l:
      0n
    case Settle{} l:
      0n
    case Quit{} l:
      0n

def Step.act(s: Step) -> Act:
  match s:
    case Step{act, job}:
      act

def Step.job(s: Step) -> Job:
  match s:
    case Step{act, job}:
      job

def tally.add(t: Tally, +a: Act, +job: Job) -> Tally:
  match t:
    case Tally{s, l}:
      Tally{Nat.add(s, tally.send(a, Job.live(job))), Nat.add(l, tally.late(a, Job.left(job), Job.live(job)))}

def run.go(gots: List<&2, Got>, +fails: Nat, +budget: Nat, +job: Job, +t: Tally) -> Tally:
  match gots:
    case Nil{}:
      t
    case g <> rest:
      +st = step(fails, budget, job, g)
      run.go(rest, fails, budget, Step.job(st), tally.add(t, Step.act(st), job))

def run(+fails: Nat, +budget: Nat, gots: List<&2, Got>) -> Tally:
  run.go(gots, fails, budget, NoJob{}, Tally{0n, 0n})

def Tally.sends(t: Tally) -> Nat:
  match t:
    case Tally{sends, late}:
      sends

def Tally.late(t: Tally) -> Nat:
  match t:
    case Tally{sends, late}:
      late

def stall.next(+idle: Nat) -> Nat:
  Nat.add(idle, idle)

type Idle is Data:
  IdleStall{at: Nat}
  IdleClose{at: Nat}

def idle.sel(over: Bool, +stall: Idle, on: Idle) -> Idle:
  match over:
    case True{}:
      stall
    case False{}:
      on

def idle.go(gs: List<&2, Nat>, +d: Nat, +last: Nat) -> Idle:
  match gs:
    case Nil{}:
      IdleClose{last}
    case +g <> rest:
      idle.sel(Nat.is_gt(g, d), IdleStall{Nat.add(last, d)}, idle.go(rest, d, Nat.add(last, g)))

def idle(gs: List<&2, Nat>, +d: Nat) -> Idle:
  match gs:
    case Nil{}:
      IdleStall{d}
    case +g <> rest:
      idle.sel(Nat.is_gt(g, d), IdleStall{d}, idle.go(rest, d, g))

def Idle.at(i: Idle) -> Nat:
  match i:
    case IdleStall{at}:
      at
    case IdleClose{at}:
      at

def idle.life.sel(over: Bool, +last: Nat, on: Nat) -> Nat:
  match over:
    case True{}:
      last
    case False{}:
      on

def idle.life.go(gs: List<&2, Nat>, +d: Nat, +last: Nat) -> Nat:
  match gs:
    case Nil{}:
      last
    case +g <> rest:
      idle.life.sel(Nat.is_gt(g, d), last, idle.life.go(rest, d, Nat.add(last, g)))

def idle.life(gs: List<&2, Nat>, +d: Nat) -> Nat:
  match gs:
    case Nil{}:
      0n
    case +g <> rest:
      idle.life.sel(Nat.is_gt(g, d), 0n, idle.life.go(rest, d, g))

type Wake is Data:
  WakeStall{}
  WakeSleep{us: Nat}

def idle.wake.sel(early: Bool, left: Nat) -> Wake:
  match early:
    case True{}:
      WakeSleep{left}
    case False{}:
      WakeStall{}

def idle.wake(held: Bool, +since: Nat, +d: Nat) -> Wake:
  match held:
    case True{}:
      WakeSleep{d}
    case False{}:
      idle.wake.sel(Nat.is_gt(d, since), Nat.sub(d, since))

def idle.arm(nan: Bool, neg: Bool, whole: Nat, frac: Bool) -> Bool:
  Bool.and(Bool.not(Bool.or(nan, neg)), Bool.or(Nat.is_gt(whole, 0n), frac))

type IdleEv is Data:
  IdleLife{now: Nat}
  IdleHold{}
  IdleFree{now: Nat}
  IdleFire{now: Nat}

type IdleSt is Data:
  IdleSt{d: Nat, last: Nat, holds: Nat, over: Bool}

def idle.held(holds: Nat) -> Bool:
  match holds:
    case 0n:
      False{}
    case 1n+p:
      True{}

def idle.drop(holds: Nat) -> Nat:
  match holds:
    case 0n:
      0n
    case 1n+p:
      p

def idle.fired(+d: Nat, +last: Nat, +holds: Nat, w: Wake) -> IdleSt & Maybe<&2, Wake>:
  match w:
    case WakeStall{}:
      (IdleSt{d, last, holds, True{}}, Some{WakeStall{}})
    case WakeSleep{us}:
      (IdleSt{d, last, holds, False{}}, Some{WakeSleep{us}})

def idle.live(+d: Nat, +last: Nat, +holds: Nat, e: IdleEv) -> IdleSt & Maybe<&2, Wake>:
  match e:
    case IdleLife{now}:
      (IdleSt{d, Nat.max(last, now), holds, False{}}, None{})
    case IdleHold{}:
      (IdleSt{d, last, 1n+holds, False{}}, None{})
    case IdleFree{now}:
      (IdleSt{d, Nat.max(last, now), idle.drop(holds), False{}}, None{})
    case IdleFire{now}:
      idle.fired(d, last, holds, idle.wake(idle.held(holds), Nat.sub(now, last), d))

def idle.step(s: IdleSt, e: IdleEv) -> IdleSt & Maybe<&2, Wake>:
  match s:
    case IdleSt{d, last, holds, over}:
      match over:
        case True{}:
          (IdleSt{d, last, holds, True{}}, None{})
        case False{}:
          idle.live(d, last, holds, e)

def idle.open(+d: Nat) -> IdleSt & Maybe<&2, Wake>:
  idle.step(IdleSt{d, 0n, 0n, False{}}, IdleFire{0n})
