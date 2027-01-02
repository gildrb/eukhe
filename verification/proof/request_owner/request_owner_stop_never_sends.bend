import Base
import ../../bend/request_owner.bend as R
import ../../laws/request_owner.bend as L

def L.request_owner_stop_never_sends(dedup, sends, resends, attempt, max_retries):
  match sends:
    case 0n:
      {==}
    case 1n+s:
      {==}
