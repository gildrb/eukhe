import Base
import ./cron.bend as Cr

type Plan is Data:
  POnce{}
  PEvery{ms: Nat}
  PRule{}

type Fact is Data:
  Fact{st: Cr.Status, plan: Plan, next: Maybe<&2, Nat>, streak: Nat}

type Next is Data:
  NNone{}
  NAt{ms: Nat}
  NRoll{}

type Who is Data:
  Mine{running: Bool}
  Theirs{dead: Bool}

type Halt is Data:
  HPause{}
  HStop{}
  HDelete{}

type Ask is Data:
  AskTake{f: Fact, claimed: Bool, due: Nat, now: Nat}
  AskClear{w: Who}
  AskRecover{f: Fact, cleared: Bool}
  AskFinish{f: Fact, ran: Bool, failed: Bool, now: Nat}
  AskCancel{f: Fact}
  AskResume{f: Fact, now: Nat}
  AskHalt{f: Fact, how: Halt}
  AskEdit{f: Fact, at: Maybe<&2, Nat>}
  AskMake{at: Nat}
  AskOpen{update: Bool}

type Took is Data:
  Keep{}
  Roll{n: Next}
  Claimed{n: Next}

type Back is Data:
  Kept{}
  Interrupted{st: Cr.Status, next: Maybe<&2, Nat>}
  Refire{}

type Fin is Data:
  Untouched{}
  Ran{st: Cr.Status, n: Next, k: Nat}
  Skipped{st: Cr.Status, n: Next, k: Nat}

type Cut is Data:
  Same{}
  Cut{st: Cr.Status, next: Maybe<&2, Nat>}

type Again is Data:
  Resumed{st: Cr.Status, n: Next, k: Nat}
  Ended{}
  NotRecurring{}

type Edit is Data:
  Locked{}
  Edited{st: Cr.Status, next: Maybe<&2, Nat>}

type Made is Data:
  Made{st: Cr.Status, next: Nat, k: Nat}

def MINUTE() -> Nat:
  60000n

def pause(k: Nat, +u: Nat) -> Nat:
  Nat.mul(Cr.delay(k), u)

def as_next(m: Maybe<&2, Nat>) -> Next:
  match m:
    case None{}:
      NNone{}
    case Some{n}:
      NAt{n}

def roll(p: Plan, +now: Nat) -> Next:
  match p:
    case POnce{}:
      NNone{}
    case PEvery{ms}:
      NAt{Nat.add(now, ms)}
    case PRule{}:
      NRoll{}

def plan_once(p: Plan) -> Bool:
  match p:
    case POnce{}:
      True{}
    case PEvery{ms}:
      False{}
    case PRule{}:
      False{}

def take.due(due: Bool, claimed: Bool, p: Plan, +now: Nat) -> Took:
  match due:
    case False{}:
      Keep{}
    case True{}:
      match claimed:
        case True{}:
          Roll{roll(p, now)}
        case False{}:
          Claimed{roll(p, now)}

def take.next(nx: Maybe<&2, Nat>, +due: Nat, claimed: Bool, p: Plan, +now: Nat) -> Took:
  match nx:
    case None{}:
      Keep{}
    case Some{n}:
      take.due(Nat.is_le(n, due), claimed, p, now)

def take(f: Fact, claimed: Bool, +due: Nat, +now: Nat) -> Took:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          take.next(nx, due, claimed, p, now)
        case Cr.Paused{}:
          Keep{}
        case Cr.Finished{}:
          Keep{}
        case Cr.Cancelled{}:
          Keep{}

def clear(w: Who) -> Bool:
  match w:
    case Mine{running}:
      Bool.not(running)
    case Theirs{dead}:
      dead

def recover.go(st: Cr.Status, once: Bool, nx: Maybe<&2, Nat>) -> Back:
  match st:
    case Cr.Active{}:
      match once:
        case True{}:
          Refire{}
        case False{}:
          Interrupted{Cr.Active{}, nx}
    case Cr.Paused{}:
      Kept{}
    case Cr.Finished{}:
      Kept{}
    case Cr.Cancelled{}:
      Kept{}

def recover(f: Fact, cleared: Bool) -> Back:
  match f:
    case Fact{st, p, nx, k}:
      match cleared:
        case False{}:
          Kept{}
        case True{}:
          recover.go(st, plan_once(p), nx)

def outcome(failed: Bool, ran: Bool) -> Cr.Out:
  match failed:
    case True{}:
      Cr.Loss{}
    case False{}:
      match ran:
        case True{}:
          Cr.Win{}
        case False{}:
          Cr.Skip{}

def finish.fail(under: Bool, +now: Nat, nx: Maybe<&2, Nat>, +k: Nat, +u: Nat) -> Fin:
  match under:
    case True{}:
      Ran{Cr.Active{}, NAt{Cr.later(nx, Nat.add(now, pause(k, u)))}, k}
    case False{}:
      Ran{Cr.Paused{}, NNone{}, k}

def finish.win(once: Bool, nx: Maybe<&2, Nat>) -> Fin:
  match once:
    case True{}:
      Ran{Cr.Finished{}, NNone{}, 0n}
    case False{}:
      Ran{Cr.Active{}, as_next(nx), 0n}

def finish.loss(once: Bool, +now: Nat, nx: Maybe<&2, Nat>, +k: Nat, +u: Nat) -> Fin:
  match once:
    case True{}:
      Ran{Cr.Finished{}, NNone{}, 1n+k}
    case False{}:
      finish.fail(Nat.is_lt(1n+k, Cr.CAP()), now, nx, 1n+k, u)

def finish.skip(once: Bool, p: Plan, +k: Nat, +now: Nat) -> Fin:
  match once:
    case True{}:
      Skipped{Cr.Finished{}, NNone{}, k}
    case False{}:
      Skipped{Cr.Active{}, roll(p, now), k}

def finish.active(o: Cr.Out, +p: Plan, nx: Maybe<&2, Nat>, +k: Nat, +now: Nat, +u: Nat) -> Fin:
  match o:
    case Cr.Win{}:
      finish.win(plan_once(p), nx)
    case Cr.Loss{}:
      finish.loss(plan_once(p), now, nx, k, u)
    case Cr.Skip{}:
      finish.skip(plan_once(p), p, k, now)

def finish(+u: Nat, f: Fact, ran: Bool, failed: Bool, +now: Nat) -> Fin:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          finish.active(outcome(failed, ran), p, nx, k, now, u)
        case Cr.Paused{}:
          Untouched{}
        case Cr.Finished{}:
          Untouched{}
        case Cr.Cancelled{}:
          Untouched{}

def cancel(f: Fact) -> Cut:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Cancelled{}:
          Same{}
        case Cr.Active{}:
          Cut{Cr.Cancelled{}, None{}}
        case Cr.Paused{}:
          Cut{Cr.Cancelled{}, None{}}
        case Cr.Finished{}:
          Cut{Cr.Cancelled{}, None{}}

def resume.plan(p: Plan, +now: Nat) -> Again:
  match p:
    case POnce{}:
      NotRecurring{}
    case PEvery{ms}:
      Resumed{Cr.Active{}, NAt{Nat.add(now, ms)}, 0n}
    case PRule{}:
      Resumed{Cr.Active{}, NRoll{}, 0n}

def resume(f: Fact, +now: Nat) -> Again:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          resume.plan(p, now)
        case Cr.Paused{}:
          resume.plan(p, now)
        case Cr.Finished{}:
          Ended{}
        case Cr.Cancelled{}:
          Ended{}

def halt.pause(f: Fact) -> Cut:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          Cut{Cr.Paused{}, None{}}
        case Cr.Paused{}:
          Cut{Cr.Paused{}, None{}}
        case Cr.Finished{}:
          Same{}
        case Cr.Cancelled{}:
          Same{}

def halt.stop(f: Fact) -> Cut:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          Cut{Cr.Cancelled{}, None{}}
        case Cr.Paused{}:
          Cut{Cr.Cancelled{}, None{}}
        case Cr.Finished{}:
          Same{}
        case Cr.Cancelled{}:
          Same{}

def halt.delete(f: Fact) -> Cut:
  match f:
    case Fact{st, p, nx, k}:
      Cut{Cr.Cancelled{}, None{}}

def halt(f: Fact, how: Halt) -> Cut:
  match how:
    case HPause{}:
      halt.pause(f)
    case HStop{}:
      halt.stop(f)
    case HDelete{}:
      halt.delete(f)

def edit.active(nx: Maybe<&2, Nat>, at: Maybe<&2, Nat>) -> Edit:
  match at:
    case None{}:
      Edited{Cr.Active{}, nx}
    case Some{a}:
      Edited{Cr.Active{}, Some{a}}

def edit.paused(nx: Maybe<&2, Nat>, at: Maybe<&2, Nat>) -> Edit:
  match at:
    case None{}:
      Edited{Cr.Paused{}, nx}
    case Some{a}:
      Edited{Cr.Paused{}, None{}}

def edit(f: Fact, at: Maybe<&2, Nat>) -> Edit:
  match f:
    case Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          edit.active(nx, at)
        case Cr.Paused{}:
          edit.paused(nx, at)
        case Cr.Finished{}:
          Locked{}
        case Cr.Cancelled{}:
          Locked{}

def make(at: Nat) -> Made:
  Made{Cr.Active{}, at, 0n}

def open(update: Bool) -> Bool:
  update
