import Base
import ../bend/verify.bend as V
import ../bend/strength.bend as St
import ../bend/attack.bend as At
import ../spec/verified/strength.bend as S
import ../bend/ffi_attack.bend as FA
import ../bend/wire.bend as Wr
import ../spec/verified/attack.bend as SA
import ../spec/verified/attack_wire.bend as SAW
import ./base.bend as LawsBase
import ./verify.bend as Verify

def ap_agreed(m: Maybe<&2, Bool>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{yes}:
      yes

def ap_silent(m: Maybe<&2, Bool>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{yes}:
      False{}

def ap_rejected(m: Maybe<&2, Bool>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{yes}:
      Bool.not(yes)

def ap_is_unrun(o: At.Outcome) -> Bool:
  match o:
    case At.Survived{}:
      False{}
    case At.Clean{}:
      False{}
    case At.Unrun{}:
      True{}

def ap_is_clean(o: At.Outcome) -> Bool:
  match o:
    case At.Survived{}:
      False{}
    case At.Clean{}:
      True{}
    case At.Unrun{}:
      False{}

def ap_none_survived(os: List<&2, At.Outcome>) -> Bool:
  match os:
    case Nil{}:
      True{}
    case Con{o, t}:
      match o:
        case At.Survived{}:
          False{}
        case At.Clean{}:
          ap_none_survived(t)
        case At.Unrun{}:
          ap_none_survived(t)

def ap_clean_count(os: List<&2, At.Outcome>) -> Nat:
  match os:
    case Nil{}:
      0n
    case Con{o, t}:
      match o:
        case At.Survived{}:
          ap_clean_count(t)
        case At.Clean{}:
          1n+ap_clean_count(t)
        case At.Unrun{}:
          ap_clean_count(t)

def ap_witness(f: At.Finding, +ran: Bool, +passes: Bool, +real: Bool, +replacement: Bool, +agrees: Maybe<&2, Bool>) -> Bool:
  match f:
    case At.Counterexample{}:
      Bool.and(ran, Bool.and(passes, Bool.and(real, ap_agreed(agrees))))
    case At.Tested{At.Survived{}}:
      Bool.and(ran, Bool.and(passes, Bool.and(Bool.not(real), Bool.and(replacement, ap_agreed(agrees)))))
    case At.Tested{At.Clean{}}:
      Bool.and(ran, Bool.or(Bool.not(passes), Bool.or(Bool.not(Bool.or(real, replacement)), ap_rejected(agrees))))
    case At.Tested{At.Unrun{}}:
      Bool.or(Bool.not(ran), Bool.and(passes, Bool.and(Bool.or(real, replacement), ap_silent(agrees))))

law attack_witness_outcome:
  for +real: Bool
  for +ran: Bool
  for +passes: Bool
  for +replacement: Bool
  for +agrees: Maybe<&2, Bool>
  {ap_witness(At.finding(real, At.Run{ran, passes, replacement, agrees}), ran, passes, real, replacement, agrees) == True{} : Bool}

law attack_refutation_result:
  for +now: Nat
  for +base: Nat
  for conf: Bool
  for +pre: List<&2, V.Slot>
  for +post: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  {At.label(V.label(conf, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post)), now, gs, os) == St.Failed{} : St.Label} &
  {At.exit(base, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post), gs, os) == Nat.max(base, 1n) : Nat}

law attack_survives_iff:
  for +ran: Bool
  for +passes: Bool
  for +differs: Bool
  for +agrees: Maybe<&2, Bool>
  {At.is_survived(At.outcome(At.Run{ran, passes, differs, agrees})) == Bool.and(ran, Bool.and(passes, Bool.and(differs, ap_agreed(agrees)))) : Bool}

law attack_unrun_iff:
  for +ran: Bool
  for +passes: Bool
  for +differs: Bool
  for +agrees: Maybe<&2, Bool>
  {ap_is_unrun(At.outcome(At.Run{ran, passes, differs, agrees})) == Bool.or(Bool.not(ran), Bool.and(passes, Bool.and(differs, ap_silent(agrees)))) : Bool}

law attack_clean_iff:
  for +ran: Bool
  for +passes: Bool
  for +differs: Bool
  for +agrees: Maybe<&2, Bool>
  {ap_is_clean(At.outcome(At.Run{ran, passes, differs, agrees})) == Bool.and(ran, Bool.or(Bool.not(passes), Bool.or(Bool.not(differs), ap_rejected(agrees)))) : Bool}

law attack_survivor_blocks:
  for now: Nat
  for gs: List<&2, St.Gauge>
  for +pre: List<&2, At.Outcome>
  for post: List<&2, At.Outcome>
  {At.certified(now, gs, List.append(&2, At.Outcome, pre, At.Survived{} <> post)) == False{} : Bool}

law attack_never_certifies_past_a_blocking_check:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  for blocked: {St.clear(now, gs) == False{} : Bool}
  {At.certified(now, gs, os) == False{} : Bool}

law attack_none_is_strength:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {At.certified(now, gs, Nil{}) == St.certified(now, gs) : Bool}

law attack_unrun_changes_nothing:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for +pre: List<&2, At.Outcome>
  for +post: List<&2, At.Outcome>
  {At.certified(now, gs, List.append(&2, At.Outcome, pre, At.Unrun{} <> post)) == At.certified(now, gs, List.append(&2, At.Outcome, pre, post)) : Bool}

law attack_judge_only_counts_clean:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  for none: {S.strongs(now, gs) == 0n : Nat}
  for clear: {St.clear(now, gs) == True{} : Bool}
  {At.certified(now, gs, os) == Bool.and(ap_none_survived(os), Nat.is_le(2n, ap_clean_count(os))) : Bool}

law attack_label_none_is_strength:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {At.label(l, now, gs, Nil{}) == St.label(l, now, gs) : St.Label}

law attack_label_survivor_uncertified:
  for +l: V.Label
  for now: Nat
  for gs: List<&2, St.Gauge>
  for +pre: List<&2, At.Outcome>
  for post: List<&2, At.Outcome>
  for passing: {St.passes(l) == True{} : Bool}
  {At.label(l, now, gs, List.append(&2, At.Outcome, pre, At.Survived{} <> post)) == St.Uncertified{} : St.Label}

law attack_exit_none_is_strength:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  {At.exit(base, now, slots, gs, Nil{}) == St.exit(base, now, slots, gs) : Nat}

law attack_exit_survivor_never_zero:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for gs: List<&2, St.Gauge>
  for +pre: List<&2, At.Outcome>
  for post: List<&2, At.Outcome>
  for checked: {V.some(slots) == True{} : Bool}
  {Nat.is_eq(At.exit(base, now, slots, gs, List.append(&2, At.Outcome, pre, At.Survived{} <> post)), 0n) == False{} : Bool}

law attack_certified_is_spec:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  {At.certified(now, gs, os) == SA.certified(now, gs, os) : Bool}

law attack_label_is_spec:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  {At.label(l, now, gs, os) == SA.label(l, now, gs, os) : St.Label}

law attack_exit_is_spec:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  {At.exit(base, now, slots, gs, os) == SA.exit(base, now, slots, gs, os) : Nat}

law attack_example:
  {[At.outcome(At.Run{True{}, True{}, True{}, Some{True{}}}), At.outcome(At.Run{True{}, True{}, True{}, Some{False{}}}), At.outcome(At.Run{True{}, True{}, True{}, None{}}), At.outcome(At.Run{True{}, False{}, True{}, Some{True{}}}), At.outcome(At.Run{True{}, True{}, False{}, Some{True{}}}), At.outcome(At.Run{False{}, True{}, True{}, Some{True{}}})] == [At.Survived{}, At.Clean{}, At.Unrun{}, At.Clean{}, At.Clean{}, At.Unrun{}] : List<&2, At.Outcome>} &
  {[At.label(V.Passed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], []), At.label(V.Passed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], [At.Clean{}, At.Survived{}]), At.label(V.Passed{}, 7n, [St.Gauge{St.Exempt{}, St.Unmeasured{}}], [At.Clean{}]), At.label(V.Passed{}, 7n, [St.Gauge{St.Exempt{}, St.Unmeasured{}}], [At.Clean{}, At.Unrun{}, At.Clean{}]), At.label(V.Passed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{0n, 12n, 12n, 7n}}], [At.Clean{}, At.Clean{}]), At.label(V.Verified{}, 7n, [St.Gauge{St.Waived{}, St.Unmeasured{}}], [At.Clean{}, At.Clean{}, At.Survived{}]), At.label(V.Failed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], [At.Clean{}, At.Clean{}])] == [St.Passed{}, St.Uncertified{}, St.Uncertified{}, St.Passed{}, St.Uncertified{}, St.Uncertified{}, St.Failed{}] : List<&2, St.Label>} &
  {[At.exit(0n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], [At.Survived{}]), At.exit(0n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], [At.Clean{}]), At.exit(0n, 7n, [], [], [At.Survived{}]), At.exit(0n, 7n, [V.Judged{V.Refuted{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], []), At.exit(2n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}], [At.Survived{}]), At.exit(0n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Exempt{}, St.Unmeasured{}}], [At.Clean{}, At.Clean{}])] == [3n, 0n, 0n, 1n, 2n, 0n] : List<&2, Nat>}

law attack_entry_answers:
  for +q: FA.Req
  for fit: {SAW.fit_req(q) == True{} : Bool}
  {FA.ffi(SAW.w_req(q, "")) == SAW.w_reply(q) : String}

law attack_entry_reads:
  for +q: FA.Req
  for fit: {SAW.fit_req(q) == True{} : Bool}
  {SAW.read(SAW.w_req(q, "")) == Some{q} : Maybe<&2, FA.Req>}

law attack_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FA.ffi(s)) == False{} : Bool}
  exs q: FA.Req
  {s == SAW.w_req(q, "") : String} & {SAW.fit_req(q) == True{} : Bool}

law attack_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FA.ffi(s)) == True{} : Bool}
  {FA.ffi(s) == Wr.err("attack: malformed request") : String}

law attack_entry_leftover_refused:
  for +q: FA.Req
  for c: Char
  for r: String
  for fit: {SAW.fit_req(q) == True{} : Bool}
  {FA.ffi(SAW.w_req(q, SCon{c, r})) == Wr.err("attack: malformed request") : String}

law attack_entry_example:
  {[FA.ffi("0,TTT1,T"), FA.ffi("0,TTT0,"), FA.ffi("0,TFT1,T"), FA.ffi("0,FTT1,T"), FA.ffi("1,3,7,1,2,80,1,23,24,24,7,1,0,"), FA.ffi("1,3,7,1,2,80,1,23,24,24,7,0,"), FA.ffi("1,3,7,1,0,0,2,1,1,"), FA.ffi("1,3,7,1,0,0,1,1,"), FA.ffi("2,0,7,1,1,0,7,1,2,80,1,23,24,24,7,1,0,"), FA.ffi("2,0,7,1,1,0,7,1,2,80,1,23,24,24,7,0,"), FA.ffi("3,"), FA.ffi("0,TTX0,"), FA.ffi("1,3,7,0,1,3,"), FA.ffi("0,TTT0,x")] == ["0,", "2,", "1,", "2,", "4,", "3,", "3,", "4,", "3,", "0,", Wr.err("attack: malformed request"), Wr.err("attack: malformed request"), Wr.err("attack: malformed request"), Wr.err("attack: malformed request")] : List<&2, String>}
