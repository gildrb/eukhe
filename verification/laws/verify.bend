import Base
import ../bend/verify.bend as V
import ../bend/ffi_verify.bend as FV
import ../bend/wire.bend as Wr
import ../spec/verified/verify.bend as S
import ../spec/verified/verify_wire.bend as SW
import ./base.bend as LawsBase
import ../bend/attack.bend as At
import ../bend/strength.bend as St
import ../spec/verified/attack.bend as SA

def sp_is_verified(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      True{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      False{}

def sp_is_failed(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      False{}
    case V.Failed{}:
      True{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      False{}

def sp_is_passed(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      False{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      True{}

def sp_succeeds(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      True{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      True{}

def sp_ends_verified(x: V.Action) -> Bool:
  match x:
    case V.Rest{}:
      False{}
    case V.Run{i}:
      False{}
    case V.Return{}:
      False{}
    case V.End{l}:
      sp_is_verified(l)

def sp_around(pre: List<&2, V.Slot>, s: V.Slot, post: List<&2, V.Slot>) -> List<&2, V.Slot>:
  List.append(&2, V.Slot, pre, s <> post)

def sp_all_pass(n: Nat, +now: Nat) -> List<&2, V.Slot>:
  List.replicate(V.Slot, n, V.Judged{V.Confirmed{}, now})

law verify_command_expected_exit_confirms:
  for +e: Nat
  {V.grade_command(e, True{}, V.Exited{e}) == V.Confirmed{} : V.Verdict}

law verify_command_other_exit_refutes:
  for +e: Nat
  for +c: Nat
  for other: {Nat.is_eq(c, e) == False{} : Bool}
  {V.grade_command(e, True{}, V.Exited{c}) == V.Refuted{} : V.Verdict}

law verify_command_tampered_refutes:
  for e: Nat
  for ev: V.Evidence
  {V.grade_command(e, False{}, ev) == V.Refuted{} : V.Verdict}

law verify_command_no_exit_table:
  for e: Nat
  {V.grade_command(e, True{}, V.NoStatus{}) == V.Broken{} : V.Verdict} &
  {V.grade_command(e, True{}, V.TimedOut{}) == V.Broken{} : V.Verdict} &
  {V.grade_command(e, True{}, V.SpawnFailed{}) == V.Broken{} : V.Verdict} &
  {V.grade_command(e, True{}, V.Cancelled{}) == V.Unjudged{} : V.Verdict}

law verify_until_table:
  for p: Nat
  for h126: {Nat.is_eq(1n+p, 126n) == False{} : Bool}
  for h127: {Nat.is_eq(1n+p, 127n) == False{} : Bool}
  {V.grade_until(V.Exited{0n}) == V.Confirmed{} : V.Verdict} &
  {V.grade_until(V.Exited{1n+p}) == V.Refuted{} : V.Verdict} &
  {V.grade_until(V.Exited{126n}) == V.Broken{} : V.Verdict} &
  {V.grade_until(V.Exited{127n}) == V.Broken{} : V.Verdict} &
  {V.grade_until(V.NoStatus{}) == V.Broken{} : V.Verdict} &
  {V.grade_until(V.TimedOut{}) == V.Broken{} : V.Verdict} &
  {V.grade_until(V.SpawnFailed{}) == V.Broken{} : V.Verdict} &
  {V.grade_until(V.Cancelled{}) == V.Unjudged{} : V.Verdict}

law verify_judge_table:
  {V.grade_judge(V.Yes{}) == V.Confirmed{} : V.Verdict} &
  {V.grade_judge(V.No{}) == V.Refuted{} : V.Verdict} &
  {V.grade_judge(V.Unreadable{}) == V.Broken{} : V.Verdict} &
  {V.grade_judge(V.Unavailable{}) == V.Broken{} : V.Verdict} &
  {V.grade_judge(V.Stopped{}) == V.Unjudged{} : V.Verdict}

law verify_label_is_spec:
  for +conf: Bool
  for +now: Nat
  for +slots: List<&2, V.Slot>
  {V.label(conf, now, slots) == S.label(conf, now, slots) : V.Label}

law verify_no_checks_unverified:
  for conf: Bool
  for now: Nat
  {V.label(conf, now, Nil{}) == V.Unverified{} : V.Label}

law verify_unconfirmed_check_never_verified:
  for conf: Bool
  for +now: Nat
  for +pre: List<&2, V.Slot>
  for +s: V.Slot
  for post: List<&2, V.Slot>
  for un: {S.confirms(now, s) == False{} : Bool}
  {sp_succeeds(V.label(conf, now, sp_around(pre, s, post))) == False{} : Bool}

law verify_all_confirmed_verifies:
  for +now: Nat
  for +n: Nat
  {V.label(True{}, now, sp_all_pass(1n+n, now)) == V.Verified{} : V.Label}

law verify_all_confirmed_unconfined_passes:
  for +now: Nat
  for +n: Nat
  {V.label(False{}, now, sp_all_pass(1n+n, now)) == V.Passed{} : V.Label}

law verify_unconfined_qualifier_exact:
  for +conf: Bool
  for +now: Nat
  for +slots: List<&2, V.Slot>
  {sp_is_passed(V.label(conf, now, slots)) == Bool.and(Bool.not(conf), sp_succeeds(V.label(conf, now, slots))) : Bool} &
  {sp_is_verified(V.label(conf, now, slots)) == Bool.and(conf, sp_succeeds(V.label(conf, now, slots))) : Bool}

law verify_refuted_check_fails:
  for conf: Bool
  for +now: Nat
  for +pre: List<&2, V.Slot>
  for post: List<&2, V.Slot>
  {V.label(conf, now, sp_around(pre, V.Judged{V.Refuted{}, now}, post)) == V.Failed{} : V.Label}

law verify_failed_needs_refuted:
  for conf: Bool
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for none: {S.refuted(now, slots) == 0n : Nat}
  {sp_is_failed(V.label(conf, now, slots)) == False{} : Bool}

law verify_unconfined_never_verified:
  for +now: Nat
  for +slots: List<&2, V.Slot>
  for cap: Nat
  for a: V.Acc
  {sp_is_verified(V.label(V.confined(), now, slots)) == False{} : Bool} &
  {sp_ends_verified(S.action(V.advance(V.confined(), now, cap, a))) == False{} : Bool}

law verify_assign_needs_owner:
  for who: V.Actor
  for n: Nat
  for +a: V.Acc
  for other: {S.is_owner(who) == False{} : Bool}
  {V.act(who, V.Assign{n}, a) == (False{}, a) : Bool & V.Acc}

law verify_assign_too_many_refused:
  for +n: Nat
  for +a: V.Acc
  for many: {Nat.is_le(n, 64n) == False{} : Bool}
  {V.act(V.Owner{}, V.Assign{n}, a) == (False{}, a) : Bool & V.Acc}

law verify_assign_resets:
  for +n: Nat
  for rev: Nat
  for slots: List<&2, V.Slot>
  for claimed: Bool
  for tries: Nat
  for few: {Nat.is_le(n, 64n) == True{} : Bool}
  {S.admitted(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries})) == True{} : Bool} &
  {List.length(&2, V.Slot, S.slots(S.after(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries})))) == n : Nat} &
  {S.opens(S.slots(S.after(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries})))) == n : Nat} &
  {S.rev(S.after(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries}))) == 1n+rev : Nat} &
  {S.claimed(S.after(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries}))) == False{} : Bool} &
  {S.tries(S.after(V.act(V.Owner{}, V.Assign{n}, V.Acc{rev, slots, claimed, tries}))) == 0n : Nat}

law verify_claim_keeps_verdicts:
  for who: V.Actor
  for rev: Nat
  for slots: List<&2, V.Slot>
  for claimed: Bool
  for tries: Nat
  {V.act(who, V.Claim{}, V.Acc{rev, slots, claimed, tries}) == (True{}, V.Acc{rev, slots, True{}, tries}) : Bool & V.Acc}

law verify_record_needs_verifier:
  for who: V.Actor
  for of: Nat
  for i: Nat
  for v: V.Verdict
  for at: Nat
  for +a: V.Acc
  for other: {S.is_verifier(who) == False{} : Bool}
  {V.act(who, V.Record{of, i, v, at}, a) == (False{}, a) : Bool & V.Acc}

law verify_record_old_revision_refused:
  for +of: Nat
  for i: Nat
  for v: V.Verdict
  for at: Nat
  for +rev: Nat
  for slots: List<&2, V.Slot>
  for claimed: Bool
  for tries: Nat
  for old: {Nat.is_eq(of, rev) == False{} : Bool}
  {V.act(V.Verifier{}, V.Record{of, i, v, at}, V.Acc{rev, slots, claimed, tries}) == (False{}, V.Acc{rev, slots, claimed, tries}) : Bool & V.Acc}

law verify_record_missing_refused:
  for +i: Nat
  for v: V.Verdict
  for at: Nat
  for +rev: Nat
  for +slots: List<&2, V.Slot>
  for claimed: Bool
  for tries: Nat
  for none: {S.nth(i, slots) == None{} : Maybe<&2, V.Slot>}
  {V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries}) == (False{}, V.Acc{rev, slots, claimed, tries}) : Bool & V.Acc}

law verify_record_writes_one:
  for +i: Nat
  for v: V.Verdict
  for at: Nat
  for +rev: Nat
  for +slots: List<&2, V.Slot>
  for claimed: Bool
  for tries: Nat
  for +j: Nat
  for has: {Nat.is_lt(i, List.length(&2, V.Slot, slots)) == True{} : Bool}
  {S.admitted(V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries})) == True{} : Bool} &
  {S.nth(j, S.slots(S.after(V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries})))) == S.pick(Nat.is_eq(j, i), V.Judged{v, at}, S.nth(j, slots)) : Maybe<&2, V.Slot>} &
  {S.rev(S.after(V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries}))) == rev : Nat} &
  {S.claimed(S.after(V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries}))) == claimed : Bool} &
  {S.tries(S.after(V.act(V.Verifier{}, V.Record{rev, i, v, at}, V.Acc{rev, slots, claimed, tries}))) == tries : Nat}

law verify_worker_changes_no_verdict:
  for op: V.Op
  for +a: V.Acc
  {S.slots(S.after(V.act(V.Worker{}, op, a))) == S.slots(a) : List<&2, V.Slot>} &
  {S.rev(S.after(V.act(V.Worker{}, op, a))) == S.rev(a) : Nat}

law verify_advance_rests_unclaimed:
  for conf: Bool
  for now: Nat
  for cap: Nat
  for rev: Nat
  for slots: List<&2, V.Slot>
  for tries: Nat
  {V.advance(conf, now, cap, V.Acc{rev, slots, False{}, tries}) == (V.Rest{}, V.Acc{rev, slots, False{}, tries}) : V.Action & V.Acc}

law verify_advance_runs_first_due:
  for conf: Bool
  for +now: Nat
  for cap: Nat
  for rev: Nat
  for +slots: List<&2, V.Slot>
  for tries: Nat
  for left: {Nat.is_lt(S.lead(now, slots), List.length(&2, V.Slot, slots)) == True{} : Bool}
  {V.advance(conf, now, cap, V.Acc{rev, slots, True{}, tries}) == (V.Run{S.lead(now, slots)}, V.Acc{rev, slots, True{}, tries}) : V.Action & V.Acc}

law verify_success_needs_every_check:
  for +conf: Bool
  for +now: Nat
  for cap: Nat
  for +a: V.Acc
  for +l: V.Label
  for ok: {sp_succeeds(l) == True{} : Bool}
  for said: {S.action(V.advance(conf, now, cap, a)) == V.End{l} : V.Action}
  {S.label(conf, now, S.slots(a)) == l : V.Label}

law verify_advance_verified_ends:
  for +conf: Bool
  for +now: Nat
  for cap: Nat
  for rev: Nat
  for +slots: List<&2, V.Slot>
  for tries: Nat
  for +l: V.Label
  for ok: {sp_succeeds(l) == True{} : Bool}
  for all: {S.label(conf, now, slots) == l : V.Label}
  {V.advance(conf, now, cap, V.Acc{rev, slots, True{}, tries}) == (V.End{l}, V.Acc{rev, slots, False{}, 0n}) : V.Action & V.Acc}

law verify_advance_refuted_returns:
  for conf: Bool
  for +now: Nat
  for +cap: Nat
  for rev: Nat
  for +slots: List<&2, V.Slot>
  for +tries: Nat
  for done: {S.lead(now, slots) == List.length(&2, V.Slot, slots) : Nat}
  for bad: {S.label(conf, now, slots) == V.Failed{} : V.Label}
  for room: {Nat.is_lt(tries, cap) == True{} : Bool}
  {V.advance(conf, now, cap, V.Acc{rev, slots, True{}, tries}) == (V.Return{}, V.Acc{rev, slots, False{}, 1n+tries}) : V.Action & V.Acc}

law verify_advance_refuted_ends_at_cap:
  for conf: Bool
  for +now: Nat
  for +cap: Nat
  for rev: Nat
  for +slots: List<&2, V.Slot>
  for +tries: Nat
  for done: {S.lead(now, slots) == List.length(&2, V.Slot, slots) : Nat}
  for bad: {S.label(conf, now, slots) == V.Failed{} : V.Label}
  for full: {Nat.is_lt(tries, cap) == False{} : Bool}
  {V.advance(conf, now, cap, V.Acc{rev, slots, True{}, tries}) == (V.End{V.Failed{}}, V.Acc{rev, slots, False{}, 0n}) : V.Action & V.Acc}

law verify_advance_broken_returns:
  for +conf: Bool
  for +now: Nat
  for +cap: Nat
  for +rev: Nat
  for +s: V.Slot
  for +t: List<&2, V.Slot>
  for +tries: Nat
  for j: Nat
  for done: {S.lead(now, s <> t) == List.length(&2, V.Slot, s <> t) : Nat}
  for un: {S.label(conf, now, s <> t) == V.Unverified{} : V.Label}
  for room: {Nat.is_lt(tries, cap) == True{} : Bool}
  {S.action(V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries})) == V.Return{} : V.Action} &
  {S.rev(S.stepped(V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries}))) == rev : Nat} &
  {S.nth(j, S.slots(S.stepped(V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries})))) == S.rerun(now, S.nth(j, s <> t)) : Maybe<&2, V.Slot>} &
  {S.claimed(S.stepped(V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries}))) == False{} : Bool} &
  {S.tries(S.stepped(V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries}))) == 1n+tries : Nat}

law verify_advance_broken_ends_at_cap:
  for conf: Bool
  for +now: Nat
  for +cap: Nat
  for rev: Nat
  for +s: V.Slot
  for +t: List<&2, V.Slot>
  for +tries: Nat
  for done: {S.lead(now, s <> t) == List.length(&2, V.Slot, s <> t) : Nat}
  for un: {S.label(conf, now, s <> t) == V.Unverified{} : V.Label}
  for full: {Nat.is_lt(tries, cap) == False{} : Bool}
  {V.advance(conf, now, cap, V.Acc{rev, s <> t, True{}, tries}) == (V.End{V.Unverified{}}, V.Acc{rev, s <> t, False{}, 0n}) : V.Action & V.Acc}

law verify_advance_no_checks_ends:
  for conf: Bool
  for now: Nat
  for cap: Nat
  for rev: Nat
  for tries: Nat
  {V.advance(conf, now, cap, V.Acc{rev, Nil{}, True{}, tries}) == (V.End{V.Unverified{}}, V.Acc{rev, Nil{}, False{}, 0n}) : V.Action & V.Acc}

law verify_advance_keeps_verdicts:
  for +conf: Bool
  for +now: Nat
  for cap: Nat
  for +a: V.Acc
  for +j: Nat
  {S.undo_open(S.nth(j, S.slots(S.stepped(V.advance(conf, now, cap, a)))), S.nth(j, S.slots(a))) == S.nth(j, S.slots(a)) : Maybe<&2, V.Slot>} &
  {S.rev(S.stepped(V.advance(conf, now, cap, a))) == S.rev(a) : Nat}

law verify_advance_example:
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Open{}], True{}, 0n}) == (V.Run{1n}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Open{}], True{}, 0n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Confirmed{}, 7n}], True{}, 2n}) == (V.End{V.Passed{}}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Confirmed{}, 7n}], False{}, 0n}) : V.Action & V.Acc} &
  {V.advance(True{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Confirmed{}, 7n}], True{}, 2n}) == (V.End{V.Verified{}}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Confirmed{}, 7n}], False{}, 0n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Refuted{}, 7n}], True{}, 2n}) == (V.Return{}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Refuted{}, 7n}], False{}, 3n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Refuted{}, 7n}], True{}, 3n}) == (V.End{V.Failed{}}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Refuted{}, 7n}], False{}, 0n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Judged{V.Broken{}, 7n}], True{}, 1n}) == (V.Return{}, V.Acc{1n, [V.Judged{V.Confirmed{}, 7n}, V.Open{}], False{}, 2n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [V.Judged{V.Unjudged{}, 7n}, V.Judged{V.Confirmed{}, 7n}], True{}, 3n}) == (V.End{V.Unverified{}}, V.Acc{1n, [V.Judged{V.Unjudged{}, 7n}, V.Judged{V.Confirmed{}, 7n}], False{}, 0n}) : V.Action & V.Acc} &
  {V.advance(False{}, 7n, 3n, V.Acc{1n, [], True{}, 2n}) == (V.End{V.Unverified{}}, V.Acc{1n, [], False{}, 0n}) : V.Action & V.Acc}

law verify_exit_is_spec:
  for +base: Nat
  for +now: Nat
  for +slots: List<&2, V.Slot>
  {V.exit(base, now, slots) == S.exit(base, now, slots) : Nat}

law verify_exit_zero_needs_every_check:
  for base: Nat
  for +now: Nat
  for +pre: List<&2, V.Slot>
  for +s: V.Slot
  for post: List<&2, V.Slot>
  for un: {S.confirms(now, s) == False{} : Bool}
  {Nat.is_eq(V.exit(base, now, sp_around(pre, s, post)), 0n) == False{} : Bool}

law verify_exit_keeps_code_when_confirmed:
  for base: Nat
  for +now: Nat
  for +n: Nat
  {V.exit(base, now, sp_all_pass(n, now)) == base : Nat}

law verify_claims_held_never:
  for checked: Bool
  for claimed: Bool
  for ended: Bool
  {V.claims(True{}, checked, claimed, ended) == False{} : Bool}

law verify_claims_waiting_claim_judged:
  for checked: Bool
  for ended: Bool
  {V.claims(False{}, checked, True{}, ended) == True{} : Bool}

law verify_claims_unchecked_never:
  for ended: Bool
  {V.claims(False{}, False{}, False{}, ended) == False{} : Bool}

law verify_claims_ended_state_stands:
  for checked: Bool
  {V.claims(False{}, checked, False{}, True{}) == False{} : Bool}

law verify_claims_answer_is_claim:
  {V.claims(False{}, True{}, False{}, False{}) == True{} : Bool}

law verify_entry_answers:
  for +q: FV.Req
  for fit: {SW.fit_req(q) == True{} : Bool}
  {FV.ffi(SW.w_req(q, "")) == SW.w_reply(q) : String}

law verify_entry_reads:
  for +q: FV.Req
  for fit: {SW.fit_req(q) == True{} : Bool}
  {SW.read(SW.w_req(q, "")) == Some{q} : Maybe<&2, FV.Req>}

law verify_entry_read_answers:
  for +s: String
  for +q: FV.Req
  for got: {SW.read(s) == Some{q} : Maybe<&2, FV.Req>}
  {FV.ffi(s) == SW.w_reply(q) : String}

law verify_entry_malformed_exact:
  for +s: String
  for no: {SW.read(s) == None{} : Maybe<&2, FV.Req>}
  {FV.ffi(s) == Wr.err("verify: malformed request") : String}

law verify_entry_leftover_refused:
  for +q: FV.Req
  for c: Char
  for r: String
  for fit: {SW.fit_req(q) == True{} : Bool}
  {FV.ffi(SW.w_req(q, SCon{c, r})) == Wr.err("verify: malformed request") : String}

law verify_entry_unknown_tag_refused:
  for +n: Nat
  for +s: String
  for fit: {LawsBase.wire_fits(8n+n) == True{} : Bool}
  {FV.ffi(Wr.put_nat(8n+n, s)) == Wr.err("verify: malformed request") : String}

law verify_entry_example:
  {[FV.ffi("0,0,0,2,0,0,F0,"), FV.ffi("0,1,0,2,0,0,F0,"), FV.ffi("0,1,1,1,2,0,0,F0,"), FV.ffi("0,2,2,1,0,0,7,1,2,0,0,T0,"), FV.ffi("1,7,3,1,2,1,0,7,0,T0,"), FV.ffi("1,7,3,1,2,1,0,7,1,0,7,T0,"), FV.ffi("1,7,3,1,2,1,0,7,1,1,7,T0,"), FV.ffi("1,7,1,1,2,1,0,7,1,1,7,T1,"), FV.ffi("1,7,3,1,0,T2,"), FV.ffi("2,7,2,1,0,7,1,0,6,"), FV.ffi("2,7,1,1,0,7,"), FV.ffi("3,0,7,1,1,0,7,"), FV.ffi("3,0,7,1,1,0,6,"), FV.ffi("3,0,7,0,"), FV.ffi("4,0,T0,0,"), FV.ffi("4,0,T0,101,"), FV.ffi("4,0,F0,0,"), FV.ffi("4,0,T2,"), FV.ffi("4,0,T4,"), FV.ffi("5,0,1,"), FV.ffi("5,0,2,"), FV.ffi("5,0,127,"), FV.ffi("6,0,"), FV.ffi("6,3,"), FV.ffi("7,FTFF"), FV.ffi("7,FTFT"), FV.ffi("7,FTTT"), FV.ffi("7,TTTF"), FV.ffi("8,"), FV.ffi("6,0,x")] == ["T1,2,0,0,F0,", "F0,0,F0,", "T1,2,0,0,T0,", "T1,2,1,0,7,0,T0,", "1,1,1,2,1,0,7,0,T0,", "3,3,1,2,1,0,7,1,0,7,F0,", "2,1,2,1,0,7,1,1,7,F1,", "3,1,1,2,1,0,7,1,1,7,F0,", "3,2,1,0,F0,", "2,", "3,", "0,", "1,", "0,", "0,", "1,", "1,", "2,", "3,", "1,", "1,", "2,", "0,", "2,", "T", "F", "T", "F", Wr.err("verify: malformed request"), Wr.err("verify: malformed request")] : List<&2, String>}

type CheckHistory is Data:
  StartChecks{revision: Nat}
  ApplyCheck{past: CheckHistory, who: V.Actor, op: V.Op}
  AdvanceChecks{past: CheckHistory, now: Nat, cap: Nat, counterexample: Bool}

type CheckLedger is Data:
  CheckLedger{revision: Nat, required: List<&2, V.Slot>}

def sp_decisive(s: V.Slot) -> V.Slot:
  match s:
    case V.Open{}:
      V.Open{}
    case V.Judged{v, at}:
      match v:
        case V.Confirmed{}:
          V.Judged{V.Confirmed{}, at}
        case V.Refuted{}:
          V.Judged{V.Refuted{}, at}
        case V.Broken{}:
          V.Open{}
        case V.Unjudged{}:
          V.Open{}

def sp_decisions(xs: List<&2, V.Slot>) -> List<&2, V.Slot>:
  match xs:
    case Nil{}:
      Nil{}
    case h <> t:
      sp_decisive(h) <> sp_decisions(t)

def sp_projection(a: V.Acc) -> CheckLedger:
  match a:
    case V.Acc{rev, xs, claimed, tries}:
      CheckLedger{rev, sp_decisions(xs)}

def sp_overwrite(xs: List<&2, V.Slot>, i: Nat, s: V.Slot) -> List<&2, V.Slot>:
  match xs:
    case Nil{}:
      Nil{}
    case h <> t:
      match i:
        case 0n:
          s <> t
        case 1n+p:
          h <> sp_overwrite(t, p, s)

def sp_update(b: CheckLedger, who: V.Actor, op: V.Op) -> CheckLedger:
  match b:
    case CheckLedger{+rev, +xs}:
      match op:
        case V.Assign{+n}:
          Bool.pick(CheckLedger, S.is_owner(who) && Nat.is_le(n, 64n), CheckLedger{1n+rev, List.replicate(V.Slot, n, V.Open{})}, CheckLedger{rev, xs})
        case V.Claim{}:
          CheckLedger{rev, xs}
        case V.Record{of, i, v, at}:
          Bool.pick(CheckLedger, S.is_verifier(who) && Nat.is_eq(of, rev), CheckLedger{rev, sp_overwrite(xs, i, sp_decisive(V.Judged{v, at}))}, CheckLedger{rev, xs})

def sp_ledger(h: CheckHistory) -> CheckLedger:
  match h:
    case StartChecks{rev}:
      CheckLedger{rev, Nil{}}
    case ApplyCheck{past, who, op}:
      sp_update(sp_ledger(past), who, op)
    case AdvanceChecks{past, now, cap, counterexample}:
      sp_ledger(past)

def claim_slots(counterexample: Bool, now: Nat, xs: List<&2, V.Slot>) -> List<&2, V.Slot>:
  match counterexample:
    case True{}:
      sp_around(xs, V.Judged{V.Refuted{}, now}, Nil{})
    case False{}:
      xs

def keep_checks(n: Nat, a: V.Acc) -> V.Acc:
  match a:
    case V.Acc{rev, xs, claimed, tries}:
      V.Acc{rev, List.take(&2, V.Slot, xs, n), claimed, tries}

def step_checks(+now: Nat, cap: Nat, counterexample: Bool, a: V.Acc) -> V.Acc:
  match a:
    case V.Acc{rev, +xs, claimed, tries}:
      keep_checks(List.length(&2, V.Slot, xs), S.stepped(V.advance(False{}, now, cap, V.Acc{rev, claim_slots(counterexample, now, xs), claimed, tries})))

def replay_checks(h: CheckHistory) -> V.Acc:
  match h:
    case StartChecks{rev}:
      V.Acc{rev, Nil{}, False{}, 0n}
    case ApplyCheck{past, who, op}:
      S.after(V.act(who, op, replay_checks(past)))
    case AdvanceChecks{past, now, cap, counterexample}:
      step_checks(now, cap, counterexample, replay_checks(past))

def sp_end_success(action: V.Action) -> Bool:
  match action:
    case V.End{l}:
      sp_succeeds(l)
    case V.Rest{}:
      False{}
    case V.Run{i}:
      False{}
    case V.Return{}:
      False{}

type Completion is Data:
  Completion{revision: Nat, accepts: Bool, checked: V.Label, reported: St.Label, exit: Nat}

def check_completion(+rev: Nat, +xs: List<&2, V.Slot>, +now: Nat, tries: Nat, cap: Nat, base: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, At.Outcome>) -> Completion:
  action = S.action(V.advance(False{}, now, cap, V.Acc{rev, xs, True{}, tries}))
  +checked = V.label(False{}, now, xs)
  Completion{rev, sp_end_success(action), checked, At.label(checked, now, gs, os), At.exit(base, now, xs, gs, os)}

def sp_completion(b: CheckLedger, counterexample: Bool, +now: Nat, base: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, At.Outcome>) -> Completion:
  match b:
    case CheckLedger{rev, +xs}:
      match counterexample:
        case True{}:
          Completion{rev, False{}, V.Failed{}, St.Failed{}, Nat.max(base, 1n)}
        case False{}:
          +l = S.label(False{}, now, xs)
          Completion{rev, sp_succeeds(l), l, SA.label(l, now, gs, os), SA.exit(base, now, xs, gs, os)}

law verify_completion_safety:
  for +history: CheckHistory
  for +now: Nat
  for tries: Nat
  for cap: Nat
  for +counterexample: Bool
  for +base: Nat
  for +gs: List<&2, St.Gauge>
  for +os: List<&2, At.Outcome>
  {sp_projection(replay_checks(history)) == sp_ledger(history) : CheckLedger} &
  {check_completion(S.rev(replay_checks(history)), claim_slots(counterexample, now, S.slots(replay_checks(history))), now, tries, cap, base, gs, os) == sp_completion(sp_ledger(history), counterexample, now, base, gs, os) : Completion}
