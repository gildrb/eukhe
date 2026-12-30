import Base
import ./wire.bend as W
import ./verify.bend as V
import ./ffi_verify.bend as FV
import ./strength.bend as St
import ./ffi_strength.bend as FS
import ./attack.bend as At

type Req is Data:
  QOutcome{real: Bool, r: At.Run}
  QLabel{l: V.Label, now: Nat, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>}
  QExit{base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>}

def get_outcome.tag(r: W.Dec<Nat>) -> W.Dec<At.Outcome>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          W.Got{At.Survived{}, s}
        case 1n:
          W.Got{At.Clean{}, s}
        case 2n:
          W.Got{At.Unrun{}, s}
        case 3n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_outcome(s: String) -> W.Dec<At.Outcome>:
  get_outcome.tag(W.get_nat(s))

def get_outcomes(s: String) -> W.Dec<List<&2, At.Outcome>>:
  W.get_list(~At.Outcome, ~get_outcome, s)

def get_agrees.yes(r: W.Dec<Bool>) -> W.Dec<Maybe<&2, Bool>>:
  match r:
    case W.Got{yes, s}:
      W.Got{Some{yes}, s}
    case W.Bad{}:
      W.Bad{}

def get_agrees(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Bool>>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          W.Got{None{}, s}
        case 1n:
          get_agrees.yes(W.get_bool(s))
        case 2n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_req.outcome_agrees(real: Bool, ran: Bool, passes: Bool, differs: Bool, r: W.Dec<Maybe<&2, Bool>>) -> W.Dec<Req>:
  match r:
    case W.Got{agrees, s}:
      W.Got{QOutcome{real, At.Run{ran, passes, differs, agrees}}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.outcome_differs(real: Bool, ran: Bool, passes: Bool, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{differs, s}:
      get_req.outcome_agrees(real, ran, passes, differs, get_agrees(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_req.outcome_passes(real: Bool, ran: Bool, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{passes, s}:
      get_req.outcome_differs(real, ran, passes, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_req.outcome(real: Bool, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{ran, s}:
      get_req.outcome_passes(real, ran, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_req.label_os(l: V.Label, now: Nat, gs: List<&2, St.Gauge>, r: W.Dec<List<&2, At.Outcome>>) -> W.Dec<Req>:
  match r:
    case W.Got{os, s}:
      W.Got{QLabel{l, now, gs, os}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.label_gs(l: V.Label, now: Nat, r: W.Dec<List<&2, St.Gauge>>) -> W.Dec<Req>:
  match r:
    case W.Got{gs, s}:
      get_req.label_os(l, now, gs, get_outcomes(s))
    case W.Bad{}:
      W.Bad{}

def get_req.label_now(l: V.Label, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{now, s}:
      get_req.label_gs(l, now, FS.get_gauges(s))
    case W.Bad{}:
      W.Bad{}

def get_req.label(r: W.Dec<V.Label>) -> W.Dec<Req>:
  match r:
    case W.Got{l, s}:
      get_req.label_now(l, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.exit_os(base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>, r: W.Dec<List<&2, At.Outcome>>) -> W.Dec<Req>:
  match r:
    case W.Got{os, s}:
      W.Got{QExit{base, now, slots, gs, os}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.exit_gs(base: Nat, now: Nat, slots: List<&2, V.Slot>, r: W.Dec<List<&2, St.Gauge>>) -> W.Dec<Req>:
  match r:
    case W.Got{gs, s}:
      get_req.exit_os(base, now, slots, gs, get_outcomes(s))
    case W.Bad{}:
      W.Bad{}

def get_req.exit_slots(base: Nat, now: Nat, r: W.Dec<List<&2, V.Slot>>) -> W.Dec<Req>:
  match r:
    case W.Got{slots, s}:
      get_req.exit_gs(base, now, slots, FS.get_gauges(s))
    case W.Bad{}:
      W.Bad{}

def get_req.exit_now(base: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{now, s}:
      get_req.exit_slots(base, now, FV.get_slots(s))
    case W.Bad{}:
      W.Bad{}

def get_req.exit(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{base, s}:
      get_req.exit_now(base, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          get_req.outcome(False{}, W.get_bool(s))
        case 1n:
          get_req.label(FS.get_vlabel(W.get_nat(s)))
        case 2n:
          get_req.exit(W.get_nat(s))
        case 3n:
          get_req.outcome(True{}, W.get_bool(s))
        case 4n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def put_finding(f: At.Finding, rest: String) -> String:
  match f:
    case At.Counterexample{}:
      W.put_nat(3n, rest)
    case At.Tested{At.Survived{}}:
      W.put_nat(0n, rest)
    case At.Tested{At.Clean{}}:
      W.put_nat(1n, rest)
    case At.Tested{At.Unrun{}}:
      W.put_nat(2n, rest)

def answer(q: Req) -> String:
  match q:
    case QOutcome{real, r}:
      put_finding(At.finding(real, r), "")
    case QLabel{l, now, gs, os}:
      FS.put_label(At.label(l, now, gs, os), "")
    case QExit{base, now, slots, gs, os}:
      W.put_nat(At.exit(base, now, slots, gs, os), "")

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("attack: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("attack: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(W.get_nat(input)))
