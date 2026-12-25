import Base
import ../bend/verify.bend as V
import ../bend/strength.bend as St
import ../bend/ffi_strength.bend as FS
import ../bend/headless_task.bend as Ht
import ../bend/wire.bend as Wr
import ../spec/verified/verify.bend as SV
import ../spec/verified/strength.bend as S
import ../spec/verified/strength_wire.bend as SW
import ./base.bend as LawsBase

def sp_around(pre: List<&2, St.Gauge>, g: St.Gauge, post: List<&2, St.Gauge>) -> List<&2, St.Gauge>:
  List.append(&2, St.Gauge, pre, g <> post)

law strength_share_met_strong:
  for +pct: Nat
  for +c: Nat
  for +n: Nat
  for +p: Nat
  for +now: Nat
  for whole: {Nat.is_le(p, n) == True{} : Bool}
  for ran: {Nat.is_eq(n, 0n) == False{} : Bool}
  for met: {Nat.is_le(Nat.mul(1n+pct, n), Nat.mul(100n, c)) == True{} : Bool}
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Measured{c, n, p, now}}) == St.Strong{} : St.Strength}

law strength_nothing_to_break_weak:
  for pct: Nat
  for c: Nat
  for +now: Nat
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Measured{c, 0n, 0n, now}}) == St.Weak{} : St.Strength}

law strength_unmeasured_unshown:
  for pct: Nat
  for now: Nat
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Unmeasured{}}) == St.Unshown{} : St.Strength}

law strength_ungauged_free:
  for now: Nat
  for m: St.Mark
  {St.strength(now, St.Gauge{St.Exempt{}, m}) == St.Free{} : St.Strength} &
  {St.strength(now, St.Gauge{St.Waived{}, m}) == St.Free{} : St.Strength} &
  {St.strength(now, St.Gauge{St.Needs{0n}, m}) == St.Free{} : St.Strength}

law strength_short_of_share_weak:
  for +pct: Nat
  for +c: Nat
  for +n: Nat
  for +p: Nat
  for +now: Nat
  for whole: {Nat.is_le(p, n) == True{} : Bool}
  for ran: {Nat.is_eq(n, 0n) == False{} : Bool}
  for short: {Nat.is_le(Nat.mul(1n+pct, n), Nat.mul(100n, c)) == False{} : Bool}
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Measured{c, n, p, now}}) == St.Weak{} : St.Strength}

law strength_stale_mark_unshown:
  for pct: Nat
  for c: Nat
  for n: Nat
  for p: Nat
  for +at: Nat
  for +now: Nat
  for other: {Nat.is_eq(at, now) == False{} : Bool}
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Measured{c, n, p, at}}) == St.Unshown{} : St.Strength}

law strength_cut_short_unshown:
  for pct: Nat
  for c: Nat
  for +n: Nat
  for +p: Nat
  for +now: Nat
  for short: {Nat.is_lt(n, p) == True{} : Bool}
  {St.strength(now, St.Gauge{St.Needs{1n+pct}, St.Measured{c, n, p, now}}) == St.Unshown{} : St.Strength}

law strength_certified_is_spec:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {St.certified(now, gs) == S.certified(now, gs) : Bool}

law strength_blocking_check_never_certifies:
  for +now: Nat
  for +pre: List<&2, St.Gauge>
  for +g: St.Gauge
  for post: List<&2, St.Gauge>
  for weak: {S.blocking(S.strength(now, g)) == True{} : Bool}
  {St.certified(now, sp_around(pre, g, post)) == False{} : Bool}

law strength_certified_needs_strong:
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for none: {S.strongs(now, gs) == 0n : Nat}
  {St.certified(now, gs) == False{} : Bool}

law strength_label_is_spec:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {St.label(l, now, gs) == S.label(l, now, gs) : St.Label}

law strength_label_uncertified_iff:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {S.is_uncertified(St.label(l, now, gs)) == Bool.and(S.passing(l), Bool.not(S.certified(now, gs))) : Bool}

law strength_label_done_needs_certified:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for done: {S.is_done(St.label(l, now, gs)) == True{} : Bool}
  {S.certified(now, gs) == True{} : Bool}

law strength_settle_is_spec:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  {St.settle(l, now, gs) == S.settle(l, now, gs) : St.Step}

law strength_settle_unpassed_runs_nothing:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for no: {S.passing(l) == False{} : Bool}
  {St.settle(l, now, gs) == St.End{S.label(l, now, gs)} : St.Step}

law strength_settle_ends_done_certified:
  for +l: V.Label
  for +now: Nat
  for +gs: List<&2, St.Gauge>
  for done: {S.ends_done(St.settle(l, now, gs)) == True{} : Bool}
  {S.certified(now, gs) == True{} : Bool}

law strength_record_needs_verifier:
  for +who: V.Actor
  for i: Nat
  for m: St.Mark
  for +gs: List<&2, St.Gauge>
  for no: {S.is_verifier(who) == False{} : Bool}
  {St.record(who, i, m, gs) == (False{}, gs) : Bool & List<&2, St.Gauge>}

law strength_record_missing_refused:
  for +i: Nat
  for m: St.Mark
  for +gs: List<&2, St.Gauge>
  for none: {S.nth(i, gs) == None{} : Maybe<&2, St.Gauge>}
  {St.record(V.Verifier{}, i, m, gs) == (False{}, gs) : Bool & List<&2, St.Gauge>}

law strength_record_writes_one:
  for +i: Nat
  for +m: St.Mark
  for +gs: List<&2, St.Gauge>
  for +j: Nat
  for has: {Nat.is_lt(i, List.length(&2, St.Gauge, gs)) == True{} : Bool}
  {S.admitted(St.record(V.Verifier{}, i, m, gs)) == True{} : Bool} &
  {S.nth(j, S.after(St.record(V.Verifier{}, i, m, gs))) == S.remark_if(Nat.is_eq(j, i), m, S.nth(j, gs)) : Maybe<&2, St.Gauge>}

law strength_exit_is_spec:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  {St.exit(base, now, slots, gs) == S.exit(base, now, slots, gs) : Nat}

law strength_exit_uncertified_three:
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  for all: {SV.all_confirmed(now, slots) == True{} : Bool}
  for some: {Nat.is_eq(List.length(&2, V.Slot, slots), 0n) == False{} : Bool}
  for un: {S.certified(now, gs) == False{} : Bool}
  {St.exit(0n, now, slots, gs) == Ht.unjudged_code() : Nat} &
  {Ht.unjudged_code() == 3n : Nat}

law strength_exit_zero_needs_certified:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  {Nat.is_eq(St.exit(base, now, slots, gs), 0n) == Bool.and(Nat.is_eq(base, 0n), Bool.and(SV.all_confirmed(now, slots), Bool.or(Nat.is_eq(List.length(&2, V.Slot, slots), 0n), S.certified(now, gs)))) : Bool}

law strength_exit_keeps_code:
  for +p: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for +gs: List<&2, St.Gauge>
  {St.exit(1n+p, now, slots, gs) == 1n+p : Nat}

law strength_example:
  {[St.strength(7n, St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}), St.strength(7n, St.Gauge{St.Needs{80n}, St.Measured{0n, 12n, 12n, 7n}}), St.strength(7n, St.Gauge{St.Needs{80n}, St.Measured{24n, 24n, 24n, 6n}}), St.strength(7n, St.Gauge{St.Needs{80n}, St.Measured{3n, 3n, 24n, 7n}}), St.strength(7n, St.Gauge{St.Needs{80n}, St.Measured{0n, 0n, 0n, 7n}}), St.strength(7n, St.Gauge{St.Exempt{}, St.Unmeasured{}}), St.strength(7n, St.Gauge{St.Needs{0n}, St.Measured{0n, 12n, 12n, 7n}})] == [St.Strong{}, St.Weak{}, St.Unshown{}, St.Unshown{}, St.Weak{}, St.Free{}, St.Free{}] : List<&2, St.Strength>} &
  {[St.settle(V.Passed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}, St.Gauge{St.Exempt{}, St.Unmeasured{}}]), St.settle(V.Passed{}, 7n, [St.Gauge{St.Needs{80n}, St.Measured{0n, 12n, 12n, 7n}}]), St.settle(V.Passed{}, 7n, [St.Gauge{St.Exempt{}, St.Unmeasured{}}, St.Gauge{St.Needs{80n}, St.Unmeasured{}}]), St.settle(V.Failed{}, 7n, [St.Gauge{St.Needs{80n}, St.Unmeasured{}}]), St.settle(V.Passed{}, 7n, [St.Gauge{St.Exempt{}, St.Unmeasured{}}]), St.settle(V.Passed{}, 7n, [St.Gauge{St.Waived{}, St.Unmeasured{}}, St.Gauge{St.Needs{80n}, St.Measured{20n, 24n, 24n, 7n}}])] == [St.End{St.Passed{}}, St.End{St.Uncertified{}}, St.Measure{1n}, St.End{St.Failed{}}, St.End{St.Uncertified{}}, St.End{St.Passed{}}] : List<&2, St.Step>} &
  {[St.exit(0n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{0n, 12n, 12n, 7n}}]), St.exit(0n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Needs{80n}, St.Measured{23n, 24n, 24n, 7n}}]), St.exit(0n, 7n, [], []), St.exit(0n, 7n, [V.Judged{V.Refuted{}, 7n}], [St.Gauge{St.Needs{80n}, St.Unmeasured{}}]), St.exit(2n, 7n, [V.Judged{V.Confirmed{}, 7n}], [St.Gauge{St.Exempt{}, St.Unmeasured{}}])] == [3n, 0n, 0n, 1n, 2n] : List<&2, Nat>}

law strength_entry_answers:
  for +q: FS.Req
  for fit: {SW.fit_req(q) == True{} : Bool}
  {FS.ffi(SW.w_req(q, "")) == SW.w_reply(q) : String}

law strength_entry_reads:
  for +q: FS.Req
  for fit: {SW.fit_req(q) == True{} : Bool}
  {SW.read(SW.w_req(q, "")) == Some{q} : Maybe<&2, FS.Req>}

law strength_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FS.ffi(s)) == False{} : Bool}
  exs q: FS.Req
  {s == SW.w_req(q, "") : String} & {SW.fit_req(q) == True{} : Bool}

law strength_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FS.ffi(s)) == True{} : Bool}
  {FS.ffi(s) == Wr.err("strength: malformed request") : String}

law strength_entry_leftover_refused:
  for +q: FS.Req
  for c: Char
  for r: String
  for fit: {SW.fit_req(q) == True{} : Bool}
  {FS.ffi(SW.w_req(q, SCon{c, r})) == Wr.err("strength: malformed request") : String}

law strength_entry_example:
  {[FS.ffi("0,3,7,1,2,80,1,23,24,24,7,"), FS.ffi("0,3,7,1,2,80,1,0,12,12,7,"), FS.ffi("0,3,7,1,2,80,0,"), FS.ffi("1,3,7,1,2,80,1,0,12,12,7,"), FS.ffi("2,0,7,1,1,0,7,1,2,80,1,0,12,12,7,"), FS.ffi("3,2,0,1,23,24,24,7,1,2,80,0,"), FS.ffi("3,1,0,1,23,24,24,7,1,2,80,0,"), FS.ffi("4,7,2,80,1,23,24,24,7,"), FS.ffi("5,"), FS.ffi("4,7,0,0,x")] == ["1,3,", "1,4,", "0,0,", "4,", "3,", "T1,2,80,1,23,24,24,7,", "F1,2,80,0,", "0,", Wr.err("strength: malformed request"), Wr.err("strength: malformed request")] : List<&2, String>}
