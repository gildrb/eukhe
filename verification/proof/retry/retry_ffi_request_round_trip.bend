import Base
import ../../laws/retry.bend as Retry
import ./base.bend as LA

def Retry.retry_ffi_request_round_trip(q, rest, h):
  LA.rw.req_rt(q, rest, h)
