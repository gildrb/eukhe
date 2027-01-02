import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_dedup_beyond_cap_stops(sends, resends, attempt, max_retries, no):
  %Equal.sym(Bool, R.within(resends, 1n+sends), False{}, Equal.trans(Bool, R.within(resends, 1n+sends), S.fits(resends, 1n+sends), False{}, RB.fits_same(resends, 1n+sends), no)) : {L.sends_now(R.resumable.go(_, R.CutCapped{}, attempt, max_retries)) == False{} : Bool}
  RB.bounded_never_sends(R.within(max_retries, attempt), R.CutCapped{}, attempt)
