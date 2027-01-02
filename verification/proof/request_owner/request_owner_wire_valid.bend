import Base
import ../../bend/request_owner.bend as R
import ../../bend/ffi_request_owner.bend as F
import ../../bend/wire.bend as W
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ../../laws/base.bend as LawsBase
import ../base/wire.bend as LWire
import ./base.bend as RB

def wire_tail(+mode: R.Mode, +dedup: R.Dedup, +sends: Nat, +resends: Nat, +attempt: Nat, +max_retries: Nat, ok_r: {LawsBase.wire_fits(resends) == True{} : Bool}, ok_a: {LawsBase.wire_fits(attempt) == True{} : Bool}, ok_m: {LawsBase.wire_fits(max_retries) == True{} : Bool}) -> {F.parse_sends(W.Got{sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")))}, Some{mode}, Some{dedup}) == F.action_text(R.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}:
  %LWire.pw6.nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")), ok_r) : {F.parse_resends(_, Some{mode}, Some{dedup}, sends) == F.action_text(R.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}
  %LWire.pw6.nat(attempt, W.put_nat(max_retries, ""), ok_a) : {F.parse_attempt(_, Some{mode}, Some{dedup}, sends, resends) == F.action_text(R.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}
  %LWire.pw6.nat(max_retries, "", ok_m) : {F.parse_max(_, Some{mode}, Some{dedup}, sends, resends, attempt) == F.action_text(R.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}
  {==}

def wire_req(+mode: R.Mode, +dedup: R.Dedup, +sends: Nat, +resends: Nat, +attempt: Nat, +max_retries: Nat, ok_s: {LawsBase.wire_fits(sends) == True{} : Bool}, ok_r: {LawsBase.wire_fits(resends) == True{} : Bool}, ok_a: {LawsBase.wire_fits(attempt) == True{} : Bool}, ok_m: {LawsBase.wire_fits(max_retries) == True{} : Bool}) -> {F.ffi(L.request_text(mode, dedup, sends, resends, attempt, max_retries)) == F.action_text(S.decide(mode, dedup, sends, resends, attempt, max_retries)) : String}:
  match mode dedup:
    case R.Resume{} R.Undeclared{}:
      %LWire.pw6.nat(sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, ""))), ok_s) : {F.parse_sends(_, Some{R.Resume{}}, Some{R.Undeclared{}}) == F.action_text(S.decide(R.Resume{}, R.Undeclared{}, sends, resends, attempt, max_retries)) : String}
      %RB.decide_same(R.Resume{}, R.Undeclared{}, sends, resends, attempt, max_retries) : {F.parse_sends(W.Got{sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")))}, Some{R.Resume{}}, Some{R.Undeclared{}}) == F.action_text(_) : String}
      wire_tail(R.Resume{}, R.Undeclared{}, sends, resends, attempt, max_retries, ok_r, ok_a, ok_m)
    case R.Resume{} R.Lasting{}:
      %LWire.pw6.nat(sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, ""))), ok_s) : {F.parse_sends(_, Some{R.Resume{}}, Some{R.Lasting{}}) == F.action_text(S.decide(R.Resume{}, R.Lasting{}, sends, resends, attempt, max_retries)) : String}
      %RB.decide_same(R.Resume{}, R.Lasting{}, sends, resends, attempt, max_retries) : {F.parse_sends(W.Got{sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")))}, Some{R.Resume{}}, Some{R.Lasting{}}) == F.action_text(_) : String}
      wire_tail(R.Resume{}, R.Lasting{}, sends, resends, attempt, max_retries, ok_r, ok_a, ok_m)
    case R.Stop{} R.Undeclared{}:
      %LWire.pw6.nat(sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, ""))), ok_s) : {F.parse_sends(_, Some{R.Stop{}}, Some{R.Undeclared{}}) == F.action_text(S.decide(R.Stop{}, R.Undeclared{}, sends, resends, attempt, max_retries)) : String}
      %RB.decide_same(R.Stop{}, R.Undeclared{}, sends, resends, attempt, max_retries) : {F.parse_sends(W.Got{sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")))}, Some{R.Stop{}}, Some{R.Undeclared{}}) == F.action_text(_) : String}
      wire_tail(R.Stop{}, R.Undeclared{}, sends, resends, attempt, max_retries, ok_r, ok_a, ok_m)
    case R.Stop{} R.Lasting{}:
      %LWire.pw6.nat(sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, ""))), ok_s) : {F.parse_sends(_, Some{R.Stop{}}, Some{R.Lasting{}}) == F.action_text(S.decide(R.Stop{}, R.Lasting{}, sends, resends, attempt, max_retries)) : String}
      %RB.decide_same(R.Stop{}, R.Lasting{}, sends, resends, attempt, max_retries) : {F.parse_sends(W.Got{sends, W.put_nat(resends, W.put_nat(attempt, W.put_nat(max_retries, "")))}, Some{R.Stop{}}, Some{R.Lasting{}}) == F.action_text(_) : String}
      wire_tail(R.Stop{}, R.Lasting{}, sends, resends, attempt, max_retries, ok_r, ok_a, ok_m)

def L.request_owner_wire_valid(mode, dedup, sends, resends, attempt, max_retries, ok_s, ok_r, ok_a, ok_m):
  wire_req(mode, dedup, sends, resends, attempt, max_retries, ok_s, ok_r, ok_a, ok_m)
