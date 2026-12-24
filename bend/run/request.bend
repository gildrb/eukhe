import Base
import ./state.bend as RnState
import ./step.bend as RnStep

type Req is Data:
  Req{ctx: Nat, note: Nat}

def Req.ctx(q: Req) -> Nat:
  match q:
    case Req{ctx, note}:
      ctx

def Req.note(q: Req) -> Nat:
  match q:
    case Req{ctx, note}:
      note

def Req.is(a: Req, b: Req) -> Bool:
  match a b:
    case Req{c, m} Req{d, k}:
      Bool.and(Nat.is_eq(c, d), Nat.is_eq(m, k))

type Sent is Data:
  Sent{q: Req}
  Cut{q: Req}

type Reqs is Data:
  Reqs{ctx: Nat, n: Nat, note: Nat, log: List<&2, Sent>}

def Reqs.ctx(t: Reqs) -> Nat:
  match t:
    case Reqs{ctx, n, note, log}:
      ctx

def Reqs.n(t: Reqs) -> Nat:
  match t:
    case Reqs{ctx, n, note, log}:
      n

def Reqs.note(t: Reqs) -> Nat:
  match t:
    case Reqs{ctx, n, note, log}:
      note

def Reqs.log(t: Reqs) -> List<&2, Sent>:
  match t:
    case Reqs{ctx, n, note, log}:
      log

def Reqs.init() -> Reqs:
  Reqs{0n, 1n, 0n, Nil{}}

def Reqs.prepared(pa: RnState.Ph, +ctx: Nat, n: Nat, +note: Nat, log: List<&2, Sent>) -> Reqs:
  match pa:
    case RnState.Call{}:
      Reqs{ctx, n, note, Sent{Req{ctx, note}} <> log}
    case RnState.Prepare{}:
      Reqs{ctx, n, note, log}
    case RnState.Compact{over}:
      Reqs{ctx, n, note, log}
    case RnState.Tools{}:
      Reqs{ctx, n, note, log}
    case RnState.Answered{}:
      Reqs{ctx, n, note, log}
    case RnState.Aborted{}:
      Reqs{ctx, n, note, log}
    case RnState.Failed{why}:
      Reqs{ctx, n, note, log}

def Reqs.error(noted: Bool, +ctx: Nat, +n: Nat, note: Nat, log: List<&2, Sent>) -> Reqs:
  match noted:
    case True{}:
      Reqs{ctx, 1n+n, 1n+n, Cut{Req{ctx, note}} <> log}
    case False{}:
      Reqs{ctx, 1n+n, note, log}

def Reqs.reply(reply: RnState.Reply, +ctx: Nat, +n: Nat, note: Nat, log: List<&2, Sent>) -> Reqs:
  match reply:
    case RnState.Error{retryable, noted}:
      Reqs.error(noted, ctx, n, note, log)
    case RnState.Plain{}:
      Reqs{ctx, n, note, log}
    case RnState.Calls{}:
      Reqs{ctx, n, note, log}
    case RnState.Deferred{}:
      Reqs{ctx, n, note, log}
    case RnState.Overflow{cut}:
      Reqs{ctx, n, note, log}

def Reqs.compacted(got: RnState.Got, ctx: Nat, n: Nat, note: Nat, log: List<&2, Sent>) -> Reqs:
  match got:
    case RnState.Built{}:
      Reqs{1n+ctx, n, note, log}
    case RnState.Kept{}:
      Reqs{ctx, n, note, log}
    case RnState.Broke{}:
      Reqs{ctx, n, note, log}

def Reqs.rounded(pa: RnState.Ph, ctx: Nat, n: Nat, note: Nat, log: List<&2, Sent>) -> Reqs:
  match pa:
    case RnState.Prepare{}:
      Reqs{1n+ctx, 1n, 0n, log}
    case RnState.Call{}:
      Reqs{ctx, n, note, log}
    case RnState.Compact{over}:
      Reqs{ctx, n, note, log}
    case RnState.Tools{}:
      Reqs{ctx, n, note, log}
    case RnState.Answered{}:
      Reqs{ctx, n, note, log}
    case RnState.Aborted{}:
      Reqs{ctx, n, note, log}
    case RnState.Failed{why}:
      Reqs{ctx, n, note, log}

def Reqs.go(pb: RnState.Ph, e: RnState.Ev, pa: RnState.Ph, +ctx: Nat, +n: Nat, +note: Nat, log: List<&2, Sent>) -> Reqs:
  match pb e:
    case RnState.Prepare{} e:
      Reqs.prepared(pa, ctx, n, note, log)
    case RnState.Call{} RnState.Go{reply, fin, got}:
      Reqs.reply(reply, ctx, n, note, log)
    case RnState.Call{} RnState.Abort{}:
      Reqs{ctx, n, note, log}
    case RnState.Compact{over} RnState.Go{reply, fin, got}:
      Reqs.compacted(got, ctx, n, note, log)
    case RnState.Compact{over} RnState.Abort{}:
      Reqs{ctx, n, note, log}
    case RnState.Tools{} e:
      Reqs.rounded(pa, ctx, n, note, log)
    case RnState.Answered{} e:
      Reqs{ctx, n, note, log}
    case RnState.Aborted{} e:
      Reqs{ctx, n, note, log}
    case RnState.Failed{why} e:
      Reqs{ctx, n, note, log}

def Reqs.step(pb: RnState.Ph, e: RnState.Ev, pa: RnState.Ph, t: Reqs) -> Reqs:
  match t:
    case Reqs{ctx, n, note, log}:
      Reqs.go(pb, e, pa, ctx, n, note, log)

def reqs.go(evs: List<&2, RnState.Ev>, +cfg: RnState.Cfg, +s: RnState.St, t: Reqs) -> Reqs:
  match evs:
    case Nil{}:
      t
    case +e <> rest:
      +s2 = RnStep.step(cfg, s, e)
      reqs.go(rest, cfg, s2, Reqs.step(RnState.St.ph(s), e, RnState.St.ph(s2), t))

def reqs(+cfg: RnState.Cfg, evs: List<&2, RnState.Ev>) -> Reqs:
  reqs.go(evs, cfg, RnState.init(cfg), Reqs.init())

def cut_in(+q: Req, xs: List<&2, Sent>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Sent{p} <> t:
      cut_in(q, t)
    case Cut{p} <> t:
      Bool.or(Req.is(p, q), cut_in(q, t))

def fresh(+xs: List<&2, Sent>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Sent{q} <> t:
      Bool.and(Bool.not(cut_in(q, t)), fresh(t))
    case Cut{q} <> t:
      fresh(t)

type Line is Data:
  Context{ctx: Nat}
  Note{attempt: Nat}

def note.lines(note: Nat) -> List<&2, Line>:
  match note:
    case 0n:
      Nil{}
    case 1n+k:
      Note{1n+k} <> Nil{}

def Req.lines(q: Req) -> List<&2, Line>:
  match q:
    case Req{ctx, note}:
      Context{ctx} <> note.lines(note)

def logged(ls: List<&2, Line>) -> List<&2, Line>:
  match ls:
    case Nil{}:
      Nil{}
    case Context{c} <> t:
      Context{c} <> logged(t)
    case Note{a} <> t:
      logged(t)
