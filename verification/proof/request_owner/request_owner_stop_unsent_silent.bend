import Base
import ../../bend/request_owner.bend as R
import ../../laws/request_owner.bend as L

def L.request_owner_stop_unsent_silent(dedup, resends, attempt, max_retries):
  {==}
