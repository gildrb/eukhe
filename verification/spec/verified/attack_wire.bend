import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ../../bend/ffi_attack.bend as FA
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ./verify_wire.bend as SVW
import ./strength_wire.bend as SSW

def w_agrees(m: Maybe<&2, Bool>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{yes}:
      Wr.put_nat(1n, Wr.put_bool(yes, rest))

def w_run(r: At.Run, rest: String) -> String:
  match r:
    case At.Run{ran, passes, differs, agrees}:
      Wr.put_bool(ran, Wr.put_bool(passes, Wr.put_bool(differs, w_agrees(agrees, rest))))

def w_outcome(o: At.Outcome) -> Nat:
  match o:
    case At.Survived{}:
      0n
    case At.Clean{}:
      1n
    case At.Unrun{}:
      2n

def w_outcome_s(o: At.Outcome, rest: String) -> String:
  Wr.put_nat(w_outcome(o), rest)

def w_outcomes(os: List<&2, At.Outcome>, rest: String) -> String:
  Wr.put_list(~At.Outcome, ~w_outcome_s, os, rest)

def w_side(real: Bool) -> Nat:
  match real:
    case False{}:
      0n
    case True{}:
      3n

def w_finding(f: At.Finding) -> Nat:
  match f:
    case At.Counterexample{}:
      3n
    case At.Tested{o}:
      w_outcome(o)

def w_req(q: FA.Req, rest: String) -> String:
  match q:
    case FA.QOutcome{real, r}:
      Wr.put_nat(w_side(real), w_run(r, rest))
    case FA.QLabel{l, now, gs, os}:
      Wr.put_nat(1n, Wr.put_nat(SSW.w_vlabel(l), Wr.put_nat(now, SSW.w_gauges(gs, w_outcomes(os, rest)))))
    case FA.QExit{base, now, slots, gs, os}:
      Wr.put_nat(2n, Wr.put_nat(base, Wr.put_nat(now, SVW.w_slots(slots, SSW.w_gauges(gs, w_outcomes(os, rest))))))

def w_reply(q: FA.Req) -> String:
  match q:
    case FA.QOutcome{real, r}:
      Wr.put_nat(w_finding(At.finding(real, r)), "")
    case FA.QLabel{l, now, gs, os}:
      Wr.put_nat(SSW.w_label(At.label(l, now, gs, os)), "")
    case FA.QExit{base, now, slots, gs, os}:
      Wr.put_nat(At.exit(base, now, slots, gs, os), "")

def fit_outcomes(+os: List<&2, At.Outcome>) -> Bool:
  LawsBase.wire_fits(List.length(&2, At.Outcome, os))

def fit_req(q: FA.Req) -> Bool:
  match q:
    case FA.QOutcome{real, r}:
      True{}
    case FA.QLabel{l, now, gs, os}:
      Bool.and(LawsBase.wire_fits(now), Bool.and(SSW.fit_gauges(gs), fit_outcomes(os)))
    case FA.QExit{base, now, slots, gs, os}:
      Bool.and(LawsBase.wire_fits(base), Bool.and(LawsBase.wire_fits(now), Bool.and(SVW.fit_slots(slots), Bool.and(SSW.fit_gauges(gs), fit_outcomes(os)))))

def r_outcome.tag(r: Wr.Dec<Nat>) -> Wr.Dec<At.Outcome>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{At.Survived{}, s}
        case 1n:
          Wr.Got{At.Clean{}, s}
        case 2n:
          Wr.Got{At.Unrun{}, s}
        case 3n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def r_outcome(s: String) -> Wr.Dec<At.Outcome>:
  r_outcome.tag(Wr.get_nat(s))

def r_outcomes(s: String) -> Wr.Dec<List<&2, At.Outcome>>:
  Wr.get_list(~At.Outcome, ~r_outcome, s)

def r_agrees.yes(r: Wr.Dec<Bool>) -> Wr.Dec<Maybe<&2, Bool>>:
  match r:
    case Wr.Got{yes, s}:
      Wr.Got{Some{yes}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_agrees(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Bool>>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{None{}, s}
        case 1n:
          r_agrees.yes(Wr.get_bool(s))
        case 2n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.outcome_agrees(real: Bool, ran: Bool, passes: Bool, differs: Bool, r: Wr.Dec<Maybe<&2, Bool>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{agrees, s}:
      Wr.Got{FA.QOutcome{real, At.Run{ran, passes, differs, agrees}}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.outcome_differs(real: Bool, ran: Bool, passes: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{differs, s}:
      r_req.outcome_agrees(real, ran, passes, differs, r_agrees(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.outcome_passes(real: Bool, ran: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{passes, s}:
      r_req.outcome_differs(real, ran, passes, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.outcome(real: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{ran, s}:
      r_req.outcome_passes(real, ran, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.label_os(l: V.Label, now: Nat, gs: List<&2, St.Gauge>, r: Wr.Dec<List<&2, At.Outcome>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{os, s}:
      Wr.Got{FA.QLabel{l, now, gs, os}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.label_gs(l: V.Label, now: Nat, r: Wr.Dec<List<&2, St.Gauge>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{gs, s}:
      r_req.label_os(l, now, gs, r_outcomes(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.label_now(l: V.Label, r: Wr.Dec<Nat>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{now, s}:
      r_req.label_gs(l, now, SSW.r_gauges(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.label(r: Wr.Dec<V.Label>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{l, s}:
      r_req.label_now(l, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.exit_os(base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>, r: Wr.Dec<List<&2, At.Outcome>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{os, s}:
      Wr.Got{FA.QExit{base, now, slots, gs, os}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.exit_gs(base: Nat, now: Nat, slots: List<&2, V.Slot>, r: Wr.Dec<List<&2, St.Gauge>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{gs, s}:
      r_req.exit_os(base, now, slots, gs, r_outcomes(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.exit_slots(base: Nat, now: Nat, r: Wr.Dec<List<&2, V.Slot>>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{slots, s}:
      r_req.exit_gs(base, now, slots, SSW.r_gauges(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.exit_now(base: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{now, s}:
      r_req.exit_slots(base, now, SVW.r_slots(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req.exit(r: Wr.Dec<Nat>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{base, s}:
      r_req.exit_now(base, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_req(r: Wr.Dec<Nat>) -> Wr.Dec<FA.Req>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          r_req.outcome(False{}, Wr.get_bool(s))
        case 1n:
          r_req.label(SSW.r_vlabel(Wr.get_nat(s)))
        case 2n:
          r_req.exit(Wr.get_nat(s))
        case 3n:
          r_req.outcome(True{}, Wr.get_bool(s))
        case 4n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def r_whole.end(b: Bool, q: FA.Req) -> Maybe<&2, FA.Req>:
  match b:
    case True{}:
      Some{q}
    case False{}:
      None{}

def r_whole(r: Wr.Dec<FA.Req>) -> Maybe<&2, FA.Req>:
  match r:
    case Wr.Got{q, s}:
      r_whole.end(Wr.end(s), q)
    case Wr.Bad{}:
      None{}

def read(s: String) -> Maybe<&2, FA.Req>:
  r_whole(r_req(Wr.get_nat(s)))
