import Base
import ../../../bend/wire.bend as Wr
import ../../../laws/base.bend as LawsBase
import ../../../laws/wire.bend as Wire
import ../../base/wire.bend as LWire
import ../wire_nat_too_long.bend as PWireNatTooLong

def ws_and_tt(-a: Bool, -b: Bool, ha: {a == True{} : Bool}, hb: {b == True{} : Bool}) -> {Bool.and(a, b) == True{} : Bool}:
  %Equal.sym(Bool, a, True{}, ha) : {Bool.and(_, b) == True{} : Bool}
  %Equal.sym(Bool, b, True{}, hb) : {Bool.and(True{}, _) == True{} : Bool}
  {==}

def ws_err_opens(text: String) -> {LawsBase.wire_opens_err(Wr.err(text)) == True{} : Bool}:
  {==}

def ws_if(b: Bool, G: Type) -> Type:
  match b:
    case True{}:
      Unit
    case False{}:
      G

def ws_absurd(-G: Type, e: {True{} == False{} : Bool}) -> G:
  %e : ws_if(_, G)
  Unit{}

def ws_nat_answer(b: Bool, n: Nat, rest: String) -> Wr.Dec<Nat>:
  match b:
    case True{}:
      Wr.Got{n, rest}
    case False{}:
      Wr.Bad{}

def ws_nat_read.at(b: Bool, +n: Nat, +rest: String, e: {LawsBase.wire_fits(n) == b : Bool}) -> {Wr.get_nat(Wr.put_nat(n, rest)) == ws_nat_answer(b, n, rest) : Wr.Dec<Nat>}:
  match b:
    case True{}:
      Wire.wire_nat_round_trip(n, rest, e)
    case False{}:
      Wire.wire_nat_too_long(n, rest, e)

def ws_nat_read(+n: Nat, +rest: String) -> {Wr.get_nat(Wr.put_nat(n, rest)) == ws_nat_answer(LawsBase.wire_fits(n), n, rest) : Wr.Dec<Nat>}:
  ws_nat_read.at(LawsBase.wire_fits(n), n, rest, {==})
