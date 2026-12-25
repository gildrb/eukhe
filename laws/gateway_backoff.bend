import Base
import ../bend/gateway_backoff.bend as Gb
import ../bend/ffi_gateway_backoff.bend as FGb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def gb_w_req(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{d}:
      Wr.put_nat(1n, Wr.put_nat(d, rest))

def gb_fit(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{d}:
      LawsBase.wire_fits(d)

law gateway_backoff_first:
  {Gb.next(None{}) == 250n : Nat}

law gateway_backoff_doubles:
  for +d: Nat
  for small: {Nat.is_le(Nat.mul(2n, d), 10000n) == True{} : Bool}
  {Gb.next(Some{d}) == Nat.mul(2n, d) : Nat}

law gateway_backoff_capped:
  for +d: Nat
  for big: {Nat.is_le(Nat.mul(2n, d), 10000n) == False{} : Bool}
  {Gb.next(Some{d}) == 10000n : Nat}

law gateway_backoff_bounded:
  for m: Maybe<&2, Nat>
  {Nat.is_le(Gb.next(m), 10000n) == True{} : Bool}

law gateway_backoff_example:
  {[Gb.next(None{}), Gb.next(Some{250n}), Gb.next(Some{500n}), Gb.next(Some{4000n}), Gb.next(Some{5000n}), Gb.next(Some{8000n}), Gb.next(Some{10000n})] == [250n, 500n, 1000n, 8000n, 10000n, 10000n, 10000n] : List<&2, Nat>}

law gateway_backoff_entry_answers:
  for +m: Maybe<&2, Nat>
  for h: {gb_fit(m) == True{} : Bool}
  {FGb.ffi(gb_w_req(m, "")) == Wr.put_nat(Gb.next(m), "") : String}

law gateway_backoff_entry_reads:
  for +m: Maybe<&2, Nat>
  for +rest: String
  for h: {gb_fit(m) == True{} : Bool}
  {FGb.get_req(gb_w_req(m, rest)) == Wr.Got{m, rest} : Wr.Dec<Maybe<&2, Nat>>}

law gateway_backoff_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FGb.ffi(s)) == False{} : Bool}
  exs m: Maybe<&2, Nat>
  {s == gb_w_req(m, "") : String} & {gb_fit(m) == True{} : Bool}

law gateway_backoff_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FGb.ffi(s)) == True{} : Bool}
  {FGb.ffi(s) == Wr.err("gateway_backoff: malformed request") : String}

law gateway_backoff_entry_capped:
  for +d: Nat
  for h: {LawsBase.wire_fits(d) == True{} : Bool}
  for big: {Nat.is_le(Nat.mul(2n, d), 10000n) == False{} : Bool}
  {FGb.ffi(gb_w_req(Some{d}, "")) == Wr.put_nat(10000n, "") : String}

law gateway_backoff_entry_example:
  {[FGb.ffi("0,"), FGb.ffi("1,250,"), FGb.ffi("1,40,"), FGb.ffi("2,"), FGb.ffi("0,0,")] == ["250,", "500,", "80,", Wr.err("gateway_backoff: malformed request"), Wr.err("gateway_backoff: malformed request")] : List<&2, String>}
