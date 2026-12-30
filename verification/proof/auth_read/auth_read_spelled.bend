import Base
import ../../bend/auth_flight.bend as F
import ../../bend/ffi_auth_read.bend as FR
import ../../bend/wire.bend as Wr
import ../../laws/auth_read.bend as AuthRead
import ./base.bend as LAR

def AuthRead.auth_read_spelled(s, ok):
  LAR.ar.top(s, FR.get_query(Wr.get_nat(s)), LAR.ar.x.tag(s, Wr.get_nat(s), {==}), ok)
