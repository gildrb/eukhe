import Base
import ../bend/ffi_wire.bend as FWi
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

type wr.Req is Data:
  wr.Req{n: Nat, x: U32, b: Bool, a: String, xs: List<&2, Nat>}

def wr_spell(q: wr.Req, rest: String) -> String:
  match q:
    case wr.Req{n, x, b, a, xs}:
      Wr.put_nat(n, Wr.put_u32(x, Wr.put_bool(b, Wr.put_str(a, LawsBase.wire_spell_nats(xs, rest)))))

def wr_fits(q: wr.Req) -> Bool:
  match q:
    case wr.Req{n, x, b, +a, +xs}:
      Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(String.length(a)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))))

law wire_ffi_answers:
  for +q: wr.Req
  for fits: {wr_fits(q) == True{} : Bool}
  {FWi.ffi(wr_spell(q, "")) == wr_spell(q, "") : String}

law wire_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FWi.ffi(s)) == False{} : Bool}
  exs q: wr.Req
  {(s, (wr_fits(q), FWi.ffi(s))) == (wr_spell(q, ""), (True{}, wr_spell(q, ""))) : String & (Bool & String)}

law wire_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FWi.ffi(s)) == True{} : Bool}
  {FWi.ffi(s) == Wr.err("malformed wire request") : String}

law wire_ffi_example:
  {[FWi.ffi("0,0,F0,0,"), FWi.ffi("42,7,T5,héllo3,1,22,333,"), FWi.ffi(""), FWi.ffi("01,0,T0,0,"), FWi.ffi("1,1,X0,0,"), FWi.ffi("1,1,T3,ab0,"), FWi.ffi("1,1,T0,2,1,"), FWi.ffi("1,1,T0,0,x")] == ["0,0,F0,0,", "42,7,T5,héllo3,1,22,333,", "E malformed wire request", "E malformed wire request", "E malformed wire request", "E malformed wire request", "E malformed wire request", "E malformed wire request"] : List<&2, String>}

law wire_ffi_fits_witness:
  {wr_fits(wr.Req{42n, 7, True{}, "héllo", [1n, 22n, 333n]}) == True{} : Bool}
