import Base
import ../bend/ffi_wire.bend as FW
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def wire_entry_spell(+n: Nat, +x: U32, b: Bool, +a: String, +xs: List<&2, Nat>, rest: String) -> String:
  LawsBase.wire_dec(n, LawsBase.wire_dec(U32.to_nat(x), SCon{LawsBase.wire_bool_char(b), LawsBase.wire_dec_str(a, LawsBase.wire_dec_nats(xs, rest))}))

def wire_entry_fits(+n: Nat, +a: String, +xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(String.length(a)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))))

law wire_entry_echoes:
  for +n: Nat
  for +x: U32
  for +b: Bool
  for +a: String
  for +xs: List<&2, Nat>
  for h: {wire_entry_fits(n, a, xs) == True{} : Bool}
  {FW.ffi(wire_entry_spell(n, x, b, a, xs, "")) == wire_entry_spell(n, x, b, a, xs, "") : String}

law wire_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FW.ffi(s)) == False{} : Bool}
  exs n: Nat
  exs x: U32
  exs b: Bool
  exs a: String
  exs xs: List<&2, Nat>
  {s == wire_entry_spell(n, x, b, a, xs, "") : String} & {wire_entry_fits(n, a, xs) == True{} : Bool}

law wire_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FW.ffi(s)) == True{} : Bool}
  {FW.ffi(s) == Wr.err("malformed wire request") : String}

law wire_entry_example:
  {[FW.ffi("2,7,T2,hi2,1,22,"), FW.ffi("100000000000000,1,T0,0,"), FW.ffi("1,1,T0,0,x")] == ["2,7,T2,hi2,1,22,", Wr.err("malformed wire request"), Wr.err("malformed wire request")] : List<&2, String>}
