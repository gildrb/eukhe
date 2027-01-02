import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L
import ./base.bend as RB

def L.request_owner_decide_matches_spec(mode, dedup, sends, resends, attempt, max_retries):
  RB.decide_same(mode, dedup, sends, resends, attempt, max_retries)
