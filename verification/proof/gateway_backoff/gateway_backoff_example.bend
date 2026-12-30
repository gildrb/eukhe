import Base
import ../../bend/gateway_backoff.bend as Gb
import ../../bend/ffi_gateway_backoff.bend as FGb
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/gateway_backoff.bend as GatewayBackoff
import ../base/logic/nat.bend as LLogicNat

def gbe.next_is(d: Nat, w: Nat, h: {Nat.is_eq(w, Gb.next(Some{d})) == True{} : Bool}) -> {w == Gb.next(Some{d}) : Nat}:
  LLogicNat.eq_of_is_eq(w, Gb.next(Some{d}), h)

def GatewayBackoff.gateway_backoff_example():
  %gbe.next_is(250n, 500n, {==}) : {[Gb.next(None{}), _, Gb.next(Some{500n}), Gb.next(Some{4000n}), Gb.next(Some{5000n}), Gb.next(Some{8000n}), Gb.next(Some{10000n})] == [250n, 500n, 1000n, 8000n, 10000n, 10000n, 10000n] : List<&2, Nat>}
  %gbe.next_is(500n, 1000n, {==}) : {[Gb.next(None{}), 500n, _, Gb.next(Some{4000n}), Gb.next(Some{5000n}), Gb.next(Some{8000n}), Gb.next(Some{10000n})] == [250n, 500n, 1000n, 8000n, 10000n, 10000n, 10000n] : List<&2, Nat>}
  %gbe.next_is(4000n, 8000n, {==}) : {[Gb.next(None{}), 500n, 1000n, _, Gb.next(Some{5000n}), Gb.next(Some{8000n}), Gb.next(Some{10000n})] == [250n, 500n, 1000n, 8000n, 10000n, 10000n, 10000n] : List<&2, Nat>}
  %gbe.next_is(5000n, 10000n, {==}) : {[Gb.next(None{}), 500n, 1000n, 8000n, _, Gb.next(Some{8000n}), Gb.next(Some{10000n})] == [250n, 500n, 1000n, 8000n, 10000n, 10000n, 10000n] : List<&2, Nat>}
  {==}
