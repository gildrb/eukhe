import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_dedup_within_cap_sends(sends, resends, attempt, max_retries, ok):
  %Equal.sym(Bool, R.within(resends, 1n+sends), True{}, Equal.trans(Bool, R.within(resends, 1n+sends), S.fits(resends, 1n+sends), True{}, RB.fits_same(resends, 1n+sends), ok)) : {R.resumable.go(_, R.CutCapped{}, attempt, max_retries) == R.Go{} : R.Action}
  {==}
