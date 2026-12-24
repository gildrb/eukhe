import Base
import ../../bend/gateway_backoff.bend as Gb
import ../../bend/ffi_gateway_backoff.bend as FGb
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/gateway_backoff.bend as GatewayBackoff
import ./gateway_backoff_entry_reads.bend as PGatewayBackoffEntryReads

def GatewayBackoff.gateway_backoff_entry_answers(m, h):
  %Equal.sym(Wr.Dec<Maybe<&2, Nat>>, FGb.get_req(GatewayBackoff.gb_w_req(m, "")), Wr.Got{m, ""}, GatewayBackoff.gateway_backoff_entry_reads(m, "", h)) : {FGb.ffi.got(_) == Wr.put_nat(Gb.next(m), "") : String}
  {==}
