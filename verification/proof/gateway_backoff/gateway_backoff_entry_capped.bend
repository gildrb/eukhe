import Base
import ../../bend/gateway_backoff.bend as Gb
import ../../bend/ffi_gateway_backoff.bend as FGb
import ../../bend/wire.bend as Wr
import ../../laws/gateway_backoff.bend as GatewayBackoff
import ./gateway_backoff_entry_answers.bend as PGatewayBackoffEntryAnswers

def GatewayBackoff.gateway_backoff_entry_capped(d, h, big):
  %big : {FGb.ffi(GatewayBackoff.gb_w_req(Some{d}, "")) == Wr.put_nat(Gb.next.cap(_, Nat.mul(2n, d)), "") : String}
  GatewayBackoff.gateway_backoff_entry_answers(Some{d}, h)
