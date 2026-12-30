import Base
import ../../bend/run/request.bend as RnRequest
import ../../bend/run/state.bend as RnState
import ../../bend/run/step.bend as RnStep

def rm.polls(cfg: RnState.Cfg) -> Nat:
  match cfg:
    case RnState.Cfg{cap, polls, retries, notes}:
      polls

def rm.error(+cfg: RnState.Cfg, noted: Bool, retryable: Bool, r: Nat, c: Nat, a: Nat, n: Nat, p: Nat) -> RnState.St:
  match noted:
    case True{}:
      match n:
        case 1n+m:
          RnState.St{RnState.Prepare{}, r, c, a, m, rm.polls(cfg)}
        case 0n:
          RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, 0n, p}
    case False{}:
      match retryable:
        case True{}:
          match a:
            case 1n+b:
              RnState.St{RnState.Prepare{}, r, c, b, n, rm.polls(cfg)}
            case 0n:
              RnState.St{RnState.Failed{RnState.Model{}}, r, c, 0n, n, p}
        case False{}:
          RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}

def rm.call(+cfg: RnState.Cfg, reply: RnState.Reply, r: Nat, c: Nat, a: Nat, n: Nat, p: Nat) -> RnState.St:
  match reply:
    case RnState.Plain{}:
      RnState.St{RnState.Answered{}, r, c, a, n, p}
    case RnState.Calls{}:
      RnState.St{RnState.Tools{}, r, c, a, n, p}
    case RnState.Deferred{}:
      match p:
        case 1n+q:
          RnState.St{RnState.Call{}, r, c, a, n, q}
        case 0n:
          RnState.St{RnState.Failed{RnState.Polls{}}, r, c, a, n, 0n}
    case RnState.Error{retryable, noted}:
      rm.error(cfg, noted, retryable, r, c, a, n, p)
    case RnState.Overflow{cut}:
      match cut:
        case True{}:
          match c:
            case 1n+d:
              RnState.St{RnState.Compact{True{}}, r, d, a, n, p}
            case 0n:
              RnState.St{RnState.Failed{RnState.Model{}}, r, 0n, a, n, p}
        case False{}:
          RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}

def rm.compact(+cfg: RnState.Cfg, got: RnState.Got, over: Bool, r: Nat, c: Nat, a: Nat, n: Nat, p: Nat) -> RnState.St:
  match got:
    case RnState.Built{}:
      RnState.St{RnState.Prepare{}, r, c, a, n, rm.polls(cfg)}
    case RnState.Kept{}:
      match over:
        case True{}:
          RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}
        case False{}:
          RnState.St{RnState.Prepare{}, r, c, a, n, rm.polls(cfg)}
    case RnState.Broke{}:
      RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}

def rm.prepare.over(+cfg: RnState.Cfg, cut: Bool, r: Nat, c: Nat, a: Nat, n: Nat) -> RnState.St:
  match cut:
    case True{}:
      match c:
        case 1n+d:
          RnState.St{RnState.Compact{False{}}, r, d, a, n, rm.polls(cfg)}
        case 0n:
          RnState.St{RnState.Call{}, r, 0n, a, n, rm.polls(cfg)}
    case False{}:
      RnState.St{RnState.Call{}, r, c, a, n, rm.polls(cfg)}

def rm.prepare(+cfg: RnState.Cfg, reply: RnState.Reply, r: Nat, c: Nat, a: Nat, n: Nat) -> RnState.St:
  match reply:
    case RnState.Overflow{cut}:
      rm.prepare.over(cfg, cut, r, c, a, n)
    case RnState.Plain{}:
      RnState.St{RnState.Call{}, r, c, a, n, rm.polls(cfg)}
    case RnState.Calls{}:
      RnState.St{RnState.Call{}, r, c, a, n, rm.polls(cfg)}
    case RnState.Deferred{}:
      RnState.St{RnState.Call{}, r, c, a, n, rm.polls(cfg)}
    case RnState.Error{retryable, noted}:
      RnState.St{RnState.Call{}, r, c, a, n, rm.polls(cfg)}

def rm.notes(cfg: RnState.Cfg) -> Nat:
  match cfg:
    case RnState.Cfg{cap, polls, retries, notes}:
      notes

def rm.retries(cfg: RnState.Cfg) -> Nat:
  match cfg:
    case RnState.Cfg{cap, polls, retries, notes}:
      retries

def rm.tools(+cfg: RnState.Cfg, fin: RnState.Fin, r: Nat, c: Nat, a: Nat, n: Nat, p: Nat) -> RnState.St:
  match fin:
    case RnState.Stops{}:
      RnState.St{RnState.Answered{}, r, c, a, n, p}
    case RnState.Goes{}:
      match r:
        case 0n:
          RnState.St{RnState.Failed{RnState.Rounds{}}, 0n, c, a, n, p}
        case 1n+s:
          RnState.St{RnState.Prepare{}, s, 1n, rm.retries(cfg), rm.notes(cfg), rm.polls(cfg)}
    case RnState.Resets{}:
      match r:
        case 0n:
          RnState.St{RnState.Failed{RnState.Rounds{}}, 0n, c, a, n, p}
        case 1n+s:
          RnState.St{RnState.Answered{}, s, c, a, n, p}

def rm.step(+cfg: RnState.Cfg, s: RnState.St, e: RnState.Ev) -> RnState.St:
  match s:
    case RnState.St{ph, r, c, a, n, p}:
      match ph:
        case RnState.Answered{}:
          RnState.St{RnState.Answered{}, r, c, a, n, p}
        case RnState.Aborted{}:
          RnState.St{RnState.Aborted{}, r, c, a, n, p}
        case RnState.Failed{why}:
          RnState.St{RnState.Failed{why}, r, c, a, n, p}
        case RnState.Prepare{}:
          match e:
            case RnState.Abort{}:
              RnState.St{RnState.Aborted{}, r, c, a, n, p}
            case RnState.Go{reply, fin, got}:
              rm.prepare(cfg, reply, r, c, a, n)
        case RnState.Call{}:
          match e:
            case RnState.Abort{}:
              RnState.St{RnState.Aborted{}, r, c, a, n, p}
            case RnState.Go{reply, fin, got}:
              rm.call(cfg, reply, r, c, a, n, p)
        case RnState.Compact{over}:
          match e:
            case RnState.Abort{}:
              RnState.St{RnState.Aborted{}, r, c, a, n, p}
            case RnState.Go{reply, fin, got}:
              rm.compact(cfg, got, over, r, c, a, n, p)
        case RnState.Tools{}:
          match e:
            case RnState.Abort{}:
              RnState.St{RnState.Aborted{}, r, c, a, n, p}
            case RnState.Go{reply, fin, got}:
              rm.tools(cfg, fin, r, c, a, n, p)

law run_step_exact:
  for +cfg: RnState.Cfg
  for +s: RnState.St
  for +e: RnState.Ev
  {RnStep.step(cfg, s, e) == rm.step(cfg, s, e) : RnState.St}

def rm.init(cfg: RnState.Cfg) -> RnState.St:
  match cfg:
    case RnState.Cfg{cap, polls, retries, notes}:
      RnState.St{RnState.Prepare{}, Nat.sub(cap, 1n), 1n, retries, notes, polls}

def rm.run.go(evs: List<&2, RnState.Ev>, +cfg: RnState.Cfg, s: RnState.St) -> RnState.St:
  match evs:
    case Nil{}:
      s
    case e <> rest:
      rm.run.go(rest, cfg, rm.step(cfg, s, e))

def rm.run(+cfg: RnState.Cfg, evs: List<&2, RnState.Ev>) -> RnState.St:
  rm.run.go(evs, cfg, rm.init(cfg))

law run_fold_exact:
  for +cfg: RnState.Cfg
  for evs: List<&2, RnState.Ev>
  {RnStep.run(cfg, evs) == rm.run(cfg, evs) : RnState.St}

def rm.ph(s: RnState.St) -> RnState.Ph:
  match s:
    case RnState.St{ph, r, c, a, n, p}:
      ph

def rm.reqs.step(t: RnRequest.Reqs, pb: RnState.Ph, e: RnState.Ev, pa: RnState.Ph) -> RnRequest.Reqs:
  match t:
    case RnRequest.Reqs{+ctx, +n, +note, log}:
      match pb:
        case RnState.Prepare{}:
          match pa:
            case RnState.Call{}:
              RnRequest.Reqs{ctx, n, note, RnRequest.Sent{RnRequest.Req{ctx, note}} <> log}
            case RnState.Prepare{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Compact{over}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Tools{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Answered{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Aborted{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Failed{why}:
              RnRequest.Reqs{ctx, n, note, log}
        case RnState.Call{}:
          match e:
            case RnState.Abort{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Go{reply, fin, got}:
              match reply:
                case RnState.Error{retryable, noted}:
                  match noted:
                    case True{}:
                      RnRequest.Reqs{ctx, 1n+n, 1n+n, RnRequest.Cut{RnRequest.Req{ctx, note}} <> log}
                    case False{}:
                      RnRequest.Reqs{ctx, 1n+n, note, log}
                case RnState.Plain{}:
                  RnRequest.Reqs{ctx, n, note, log}
                case RnState.Calls{}:
                  RnRequest.Reqs{ctx, n, note, log}
                case RnState.Deferred{}:
                  RnRequest.Reqs{ctx, n, note, log}
                case RnState.Overflow{cut}:
                  RnRequest.Reqs{ctx, n, note, log}
        case RnState.Compact{over}:
          match e:
            case RnState.Abort{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Go{reply, fin, got}:
              match got:
                case RnState.Built{}:
                  RnRequest.Reqs{1n+ctx, n, note, log}
                case RnState.Kept{}:
                  RnRequest.Reqs{ctx, n, note, log}
                case RnState.Broke{}:
                  RnRequest.Reqs{ctx, n, note, log}
        case RnState.Tools{}:
          match pa:
            case RnState.Prepare{}:
              RnRequest.Reqs{1n+ctx, 1n, 0n, log}
            case RnState.Call{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Compact{over}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Tools{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Answered{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Aborted{}:
              RnRequest.Reqs{ctx, n, note, log}
            case RnState.Failed{why}:
              RnRequest.Reqs{ctx, n, note, log}
        case RnState.Answered{}:
          RnRequest.Reqs{ctx, n, note, log}
        case RnState.Aborted{}:
          RnRequest.Reqs{ctx, n, note, log}
        case RnState.Failed{why}:
          RnRequest.Reqs{ctx, n, note, log}

def rm.reqs.go(evs: List<&2, RnState.Ev>, +cfg: RnState.Cfg, +s: RnState.St, t: RnRequest.Reqs) -> RnRequest.Reqs:
  match evs:
    case Nil{}:
      t
    case +e <> rest:
      +s2 = rm.step(cfg, s, e)
      rm.reqs.go(rest, cfg, s2, rm.reqs.step(t, rm.ph(s), e, rm.ph(s2)))

def rm.reqs(+cfg: RnState.Cfg, evs: List<&2, RnState.Ev>) -> RnRequest.Reqs:
  rm.reqs.go(evs, cfg, rm.init(cfg), RnRequest.Reqs{0n, 1n, 0n, Nil{}})

law run_reqs_exact:
  for +cfg: RnState.Cfg
  for evs: List<&2, RnState.Ev>
  {RnRequest.reqs(cfg, evs) == rm.reqs(cfg, evs) : RnRequest.Reqs}

law run_reqs_step_exact:
  for +t: RnRequest.Reqs
  for +pb: RnState.Ph
  for +e: RnState.Ev
  for +pa: RnState.Ph
  {RnRequest.Reqs.step(pb, e, pa, t) == rm.reqs.step(t, pb, e, pa) : RnRequest.Reqs}
