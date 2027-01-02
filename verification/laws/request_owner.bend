import Base
import ../bend/request_owner.bend as R
import ../bend/ffi_request_owner.bend as F
import ../bend/wire.bend as W
import ./base.bend as LawsBase
import ../spec/request_owner/owner.bend as S

def sends_now(action: R.Action) -> Bool:
  match action:
    case R.Go{}:
      True{}
    case R.Retry{_, _}:
      False{}
    case R.End{_}:
      False{}
    case R.Silent{}:
      False{}

def retries(action: R.Action) -> Bool:
  match action:
    case R.Retry{_, _}:
      True{}
    case R.Go{}:
      False{}
    case R.End{_}:
      False{}
    case R.Silent{}:
      False{}

def ends(action: R.Action) -> Bool:
  match action:
    case R.End{_}:
      True{}
    case R.Go{}:
      False{}
    case R.Retry{_, _}:
      False{}
    case R.Silent{}:
      False{}

def mode_tag(mode: R.Mode) -> Nat:
  match mode:
    case R.Resume{}:
      0n
    case R.Stop{}:
      1n

def dedup_tag(dedup: R.Dedup) -> Nat:
  match dedup:
    case R.Undeclared{}:
      0n
    case R.Lasting{}:
      1n

def request_text(mode: R.Mode, dedup: R.Dedup, sends: Nat, resends: Nat, attempt: Nat, max_retries: Nat) -> String:
  W.put_nat(mode_tag(mode), W.put_nat(dedup_tag(dedup), W.put_nat(sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, ""))))))

law request_owner_decide_matches_spec:
  for +mode: R.Mode
  for +dedup: R.Dedup
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  {R.decide(mode, dedup, sends, resends, attempt, max_retries) == S.decide(mode, dedup, sends, resends, attempt, max_retries) : R.Action}

law request_owner_retry_next_attempt:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for ok: {S.fits(max_retries, attempt) == True{} : Bool}
  {R.decide(R.Resume{}, R.Undeclared{}, 1n+sends, resends, attempt, max_retries) == R.Retry{R.CutUndeclared{}, Nat.add(attempt, 1n)} : R.Action}

law request_owner_stop_never_sends:
  for +dedup: R.Dedup
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  {sends_now(R.decide(R.Stop{}, dedup, sends, resends, attempt, max_retries)) == False{} : Bool}

law request_owner_stop_unsent_silent:
  for +dedup: R.Dedup
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  {R.decide(R.Stop{}, dedup, 0n, resends, attempt, max_retries) == R.Silent{} : R.Action}

law request_owner_undeclared_never_sends:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  {sends_now(R.decide(R.Resume{}, R.Undeclared{}, 1n+sends, resends, attempt, max_retries)) == False{} : Bool}

law request_owner_dedup_within_cap_sends:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for ok: {S.fits(resends, 1n+sends) == True{} : Bool}
  {R.decide(R.Resume{}, R.Lasting{}, 1n+sends, resends, attempt, max_retries) == R.Go{} : R.Action}

law request_owner_dedup_beyond_cap_stops:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for no: {S.fits(resends, 1n+sends) == False{} : Bool}
  {sends_now(R.decide(R.Resume{}, R.Lasting{}, 1n+sends, resends, attempt, max_retries)) == False{} : Bool}

law request_owner_retry_within_bound:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for ok: {S.fits(max_retries, attempt) == True{} : Bool}
  {retries(R.decide(R.Resume{}, R.Undeclared{}, 1n+sends, resends, attempt, max_retries)) == True{} : Bool}

law request_owner_fail_past_bound:
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for no: {S.fits(max_retries, attempt) == False{} : Bool}
  {ends(R.decide(R.Resume{}, R.Undeclared{}, 1n+sends, resends, attempt, max_retries)) == True{} : Bool}

law request_owner_wire_valid:
  for +mode: R.Mode
  for +dedup: R.Dedup
  for +sends: Nat
  for +resends: Nat
  for +attempt: Nat
  for +max_retries: Nat
  for ok_s: {LawsBase.wire_fits(sends) == True{} : Bool}
  for ok_r: {LawsBase.wire_fits(resends) == True{} : Bool}
  for ok_a: {LawsBase.wire_fits(attempt) == True{} : Bool}
  for ok_m: {LawsBase.wire_fits(max_retries) == True{} : Bool}
  {F.ffi(request_text(mode, dedup, sends, resends, attempt, max_retries)) == F.action_text(S.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}
