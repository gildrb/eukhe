import Base
import ../../bend/request_owner.bend as R
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_undeclared_never_sends(sends, resends, attempt, max_retries):
  RB.bounded_never_sends(R.within(max_retries, attempt), R.CutUndeclared{}, attempt)
