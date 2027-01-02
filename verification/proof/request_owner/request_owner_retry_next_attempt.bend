import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_retry_next_attempt(sends, resends, attempt, max_retries, ok):
  %Equal.sym(Bool, R.within(max_retries, attempt), True{}, Equal.trans(Bool, R.within(max_retries, attempt), S.fits(max_retries, attempt), True{}, RB.fits_same(max_retries, attempt), ok)) : {R.bounded.go(_, R.CutUndeclared{}, attempt) == R.Retry{R.CutUndeclared{}, Nat.add(attempt, 1n)} : R.Action}
  {==}
