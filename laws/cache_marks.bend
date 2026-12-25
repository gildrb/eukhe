import Base
import ../bend/cache_marks.bend as Cm
import ../bend/ffi_cache_marks.bend as FCm
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_excess.of(fits: Bool, +n: Nat) -> Maybe<&2, String>:
  match fits:
    case True{}:
      None{}
    case False{}:
      Some{String.concat(["Too many cache breakpoints: the request marks ", Nat.show(n), " blocks, at most 3 are allowed"])}

def sp_excess(+n: Nat) -> Maybe<&2, String>:
  sp_excess.of(Nat.is_le(n, 3n), n)

def sp_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def sp_grant.go(ws: List<&2, Bool>, +k: Nat, +free: Nat) -> List<&2, Bool>:
  match ws:
    case Nil{}:
      Nil{}
    case +w <> t:
      Bool.and(w, Nat.is_lt(k, free)) <> sp_grant.go(t, Nat.add(sp_bit(w), k), free)

def sp_grant(placed: Nat, ws: List<&2, Bool>) -> List<&2, Bool>:
  sp_grant.go(ws, 0n, Nat.sub(4n, placed))

def sp_w_bools(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      Wr.put_bool(x, sp_w_bools(t, rest))

def sp_w_req(q: FCm.Req, rest: String) -> String:
  match q:
    case FCm.QExcess{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case FCm.QGrant{p, +ws}:
      Wr.put_nat(1n, Wr.put_nat(p, Wr.put_nat(List.length(&2, Bool, ws), sp_w_bools(ws, rest))))

def sp_w_excess(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{e}:
      Wr.put_nat(1n, Wr.put_str(e, ""))

def sp_w_reply(q: FCm.Req) -> String:
  match q:
    case FCm.QExcess{n}:
      sp_w_excess(sp_excess(n))
    case FCm.QGrant{p, ws}:
      +g = sp_grant(p, ws)
      Wr.put_nat(List.length(&2, Bool, g), sp_w_bools(g, ""))

def sp_fit_req(q: FCm.Req) -> Bool:
  match q:
    case FCm.QExcess{n}:
      LawsBase.wire_fits(n)
    case FCm.QGrant{p, ws}:
      Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(List.length(&2, Bool, ws)))

law cache_marks_excess:
  for +n: Nat
  {Cm.excess(n) == sp_excess(n) : Maybe<&2, String>}

law cache_marks_grant:
  for +placed: Nat
  for +ws: List<&2, Bool>
  {Cm.grant(placed, ws) == sp_grant(placed, ws) : List<&2, Bool>}

law cache_marks_example:
  {(Cm.grant(1n, [True{}, False{}, True{}, True{}, True{}]), (Cm.grant(1n, [True{}, True{}, True{}, True{}]), (Cm.grant(4n, [True{}]), (Cm.grant(2n, [False{}, True{}, False{}, True{}, True{}]), (Cm.excess(3n), Cm.excess(4n)))))) == ([True{}, False{}, True{}, True{}, False{}], ([True{}, True{}, True{}, False{}], ([False{}], ([False{}, True{}, False{}, True{}, False{}], (None{}, Some{"Too many cache breakpoints: the request marks 4 blocks, at most 3 are allowed"}))))) : List<&2, Bool> & (List<&2, Bool> & (List<&2, Bool> & (List<&2, Bool> & (Maybe<&2, String> & Maybe<&2, String>))))}

law cache_marks_entry_answers:
  for +q: FCm.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FCm.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law cache_marks_entry_reads:
  for +q: FCm.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FCm.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FCm.Req>}

law cache_marks_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCm.ffi(s)) == False{} : Bool}
  exs r: FCm.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law cache_marks_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FCm.ffi(s)) == True{} : Bool}
  {FCm.ffi(s) == Wr.err("cache_marks: malformed request") : String}

law cache_marks_entry_example:
  {[FCm.ffi("0,4,"), FCm.ffi("0,3,"), FCm.ffi("1,2,3,TFT"), FCm.ffi("2,0,"), FCm.ffi("0,3,x")] == ["1,77,Too many cache breakpoints: the request marks 4 blocks, at most 3 are allowed", "0,", "3,TFT", Wr.err("cache_marks: malformed request"), Wr.err("cache_marks: malformed request")] : List<&2, String>}
