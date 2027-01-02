import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_fail_past_bound(sends, resends, attempt, max_retries, no):
  %Equal.sym(Bool, R.within(max_retries, attempt), False{}, Equal.trans(Bool, R.within(max_retries, attempt), S.fits(max_retries, attempt), False{}, RB.fits_same(max_retries, attempt), no)) : {L.ends(R.bounded.go(_, R.CutUndeclared{}, attempt)) == True{} : Bool}
  {==}
