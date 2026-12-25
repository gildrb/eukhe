import Base
import ../bend/doc_plan.bend as Dp
import ../bend/ffi_doc_plan.bend as FDp
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def writes(c: Dp.Content) -> Bool:
  match c:
    case Dp.Kept{}:
      False{}
    case Dp.NewBase{}:
      True{}
    case Dp.NewDelta{}:
      True{}

law doc_plan_base_when_older:
  for +stored: Nat
  for +d: Nat
  for ops: Bool
  {Dp.content(stored, Nat.add(stored, 1n+d), ops) == Dp.NewBase{} : Dp.Content}

law doc_plan_delta_when_not_older:
  for +version: Nat
  for +d: Nat
  {Dp.content(Nat.add(version, d), version, True{}) == Dp.NewDelta{} : Dp.Content}

law doc_plan_kept_when_not_older:
  for +version: Nat
  for +d: Nat
  {Dp.content(Nat.add(version, d), version, False{}) == Dp.Kept{} : Dp.Content}

law doc_plan_unpublished_only_quiet_loaded:
  for +retire: Bool
  for +c: Dp.Change
  for +w: Bool
  for no: {Dp.publishes(retire, c, w) == False{} : Bool}
  {retire == False{} : Bool} & {c == Dp.OfLoaded{} : Dp.Change} & {w == False{} : Bool}

law doc_plan_loaded_publishes_its_write:
  for +version: Nat
  for +d: Nat
  for +stored: Nat
  for +e: Nat
  {Dp.publishes(False{}, Dp.OfLoaded{}, writes(Dp.content(Nat.add(version, d), version, False{}))) == False{} : Bool} & {Dp.publishes(False{}, Dp.OfLoaded{}, writes(Dp.content(stored, Nat.add(stored, 1n+e), False{}))) == True{} : Bool}

law doc_plan_example:
  {Dp.content(1n, 2n, False{}) == Dp.NewBase{} : Dp.Content} &
  {Dp.content(2n, 2n, True{}) == Dp.NewDelta{} : Dp.Content} &
  {Dp.content(2n, 2n, False{}) == Dp.Kept{} : Dp.Content} &
  {Dp.content(3n, 2n, True{}) == Dp.NewDelta{} : Dp.Content} &
  {Dp.publishes(False{}, Dp.OfLoaded{}, False{}) == False{} : Bool} &
  {Dp.publishes(False{}, Dp.Fresh{}, False{}) == True{} : Bool}

def spell_change(c: Dp.Change, rest: String) -> String:
  match c:
    case Dp.NoChange{}:
      Wr.put_nat(0n, rest)
    case Dp.Fresh{}:
      Wr.put_nat(1n, rest)
    case Dp.OfLoaded{}:
      Wr.put_nat(2n, rest)

def spell_req(q: FDp.Req, rest: String) -> String:
  match q:
    case FDp.QContent{s, v, o}:
      Wr.put_nat(0n, Wr.put_nat(s, Wr.put_nat(v, Wr.put_bool(o, rest))))
    case FDp.QPublishes{re, c, w}:
      Wr.put_nat(1n, Wr.put_bool(re, spell_change(c, Wr.put_bool(w, rest))))

def spell_content(c: Dp.Content) -> String:
  match c:
    case Dp.Kept{}:
      Wr.put_nat(0n, "")
    case Dp.NewBase{}:
      Wr.put_nat(1n, "")
    case Dp.NewDelta{}:
      Wr.put_nat(2n, "")

def answer_spec(q: FDp.Req) -> String:
  match q:
    case FDp.QContent{s, v, o}:
      spell_content(Dp.content(s, v, o))
    case FDp.QPublishes{re, c, w}:
      Wr.put_bool(Dp.publishes(re, c, w), "")

def req_fits(q: FDp.Req) -> Bool:
  match q:
    case FDp.QContent{+s, +v, o}:
      Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(v))
    case FDp.QPublishes{re, c, w}:
      True{}

type LeftOver is Data:
  LeftOver{req: FDp.Req, head: Char, tail: String}

def left_req(w: LeftOver) -> FDp.Req:
  match w:
    case LeftOver{q, h, t}:
      q

def spell_left_over(w: LeftOver) -> String:
  match w:
    case LeftOver{q, h, t}:
      spell_req(q, SCon{h, t})

law doc_plan_ffi_answers:
  for +q: FDp.Req
  for fit: {req_fits(q) == True{} : Bool}
  {FDp.ffi(spell_req(q, "")) == answer_spec(q) : String}

law doc_plan_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FDp.ffi(s)) == False{} : Bool}
  exs q: FDp.Req
  {s == spell_req(q, "") : String} & {req_fits(q) == True{} : Bool}

law doc_plan_ffi_left_over:
  for +q: FDp.Req
  for +h: Char
  for +t: String
  for fit: {req_fits(q) == True{} : Bool}
  {FDp.ffi(spell_req(q, SCon{h, t})) == Wr.err("doc_plan: input left after the request") : String}

law doc_plan_ffi_left_over_exact:
  for +s: String
  for e: {FDp.ffi(s) == Wr.err("doc_plan: input left after the request") : String}
  exs w: LeftOver
  {s == spell_left_over(w) : String} & {req_fits(left_req(w)) == True{} : Bool}

law doc_plan_ffi_errors:
  for +s: String
  for e: {LawsBase.wire_opens_err(FDp.ffi(s)) == True{} : Bool}
  {Bool.or(LawsBase.text_same(FDp.ffi(s), Wr.err("doc_plan: malformed request")), LawsBase.text_same(FDp.ffi(s), Wr.err("doc_plan: input left after the request"))) == True{} : Bool}

law doc_plan_ffi_example:
  {FDp.ffi("0,1,2,F") == "1," : String} &
  {FDp.ffi("1,F2,F") == "F" : String} &
  {FDp.ffi("1,F3,F") == Wr.err("doc_plan: malformed request") : String} &
  {FDp.ffi("0,1,2,") == Wr.err("doc_plan: malformed request") : String} &
  {FDp.ffi("1,T0,Tx") == Wr.err("doc_plan: input left after the request") : String}
