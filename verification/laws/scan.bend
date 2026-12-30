import Base
import ../bend/scan.bend as Sc
import ../bend/ffi_scan.bend as FSc
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def asc_spec() -> String:
  "ascending"

def desc_spec() -> String:
  "descending"

def name_spec(o: Sc.Order) -> String:
  match o:
    case Sc.Asc{}:
      asc_spec()
    case Sc.Desc{}:
      desc_spec()

def invalid_spec() -> String:
  "Invalid storage cursor"

def mismatch_spec(o: Sc.Order, a: Sc.Order) -> String:
  String.concat(["The cursor continues a ", name_spec(o), " scan; the query asks for ", name_spec(a)])

def eq_spec(a: Sc.Order, b: Sc.Order) -> Bool:
  match a b:
    case Sc.Asc{} Sc.Asc{}:
      True{}
    case Sc.Asc{} Sc.Desc{}:
      False{}
    case Sc.Desc{} Sc.Asc{}:
      False{}
    case Sc.Desc{} Sc.Desc{}:
      True{}

def safe_spec(a: Sc.After) -> Bool:
  match a:
    case Sc.NoAfter{}:
      False{}
    case Sc.BadAfter{}:
      False{}
    case Sc.SafeAfter{}:
      True{}

def id_spec(c: Maybe<&2, Sc.After>) -> Sc.Id:
  match c:
    case None{}:
      Sc.NoId{}
    case Some{a}:
      match a:
        case Sc.NoAfter{}:
          Sc.NoId{}
        case Sc.BadAfter{}:
          Sc.RefuseId{invalid_spec()}
        case Sc.SafeAfter{}:
          Sc.UseId{}

def order_of(x: Sc.Start) -> Maybe<&2, Sc.Order>:
  match x:
    case Sc.Begin{o, a}:
      Some{o}
    case Sc.Refuse{t}:
      None{}

def mark_of(o: Sc.Order) -> Sc.Mark:
  match o:
    case Sc.Asc{}:
      Sc.AscMark{}
    case Sc.Desc{}:
      Sc.DescMark{}

law scan_start_fresh:
  for +a: Sc.Order
  for +fallback: Sc.Order
  {Sc.start(None{}, None{}, fallback) == Sc.Begin{fallback, False{}} : Sc.Start} &
  {Sc.start(Some{a}, None{}, fallback) == Sc.Begin{a, False{}} : Sc.Start}

law scan_start_continues:
  for +o: Sc.Order
  for +fallback: Sc.Order
  {Sc.start(None{}, Some{Sc.Cursor{Sc.SafeAfter{}, mark_of(o)}}, fallback) == Sc.Begin{o, True{}} : Sc.Start} &
  {Sc.start(Some{o}, Some{Sc.Cursor{Sc.SafeAfter{}, mark_of(o)}}, fallback) == Sc.Begin{o, True{}} : Sc.Start}

law scan_start_old_cursor:
  for +fallback: Sc.Order
  {Sc.start(None{}, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.NoMark{}}}, fallback) == Sc.Begin{fallback, True{}} : Sc.Start} &
  {Sc.start(Some{fallback}, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.NoMark{}}}, fallback) == Sc.Begin{fallback, True{}} : Sc.Start}

law scan_start_bad_after:
  for asked: Maybe<&2, Sc.Order>
  for m: Sc.Mark
  for fallback: Sc.Order
  for +a: Sc.After
  for bad: {safe_spec(a) == False{} : Bool}
  {Sc.start(asked, Some{Sc.Cursor{a, m}}, fallback) == Sc.Refuse{"Invalid storage cursor"} : Sc.Start}

law scan_start_bad_mark:
  for asked: Maybe<&2, Sc.Order>
  for fallback: Sc.Order
  {Sc.start(asked, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.BadMark{}}}, fallback) == Sc.Refuse{"Invalid storage cursor"} : Sc.Start}

law scan_start_mismatch:
  for +o: Sc.Order
  for +a: Sc.Order
  for +fallback: Sc.Order
  for other: {eq_spec(o, a) == False{} : Bool}
  {Sc.start(Some{a}, Some{Sc.Cursor{Sc.SafeAfter{}, mark_of(o)}}, fallback) == Sc.Refuse{mismatch_spec(o, a)} : Sc.Start} &
  {Sc.start(Some{a}, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.NoMark{}}}, o) == Sc.Refuse{mismatch_spec(o, a)} : Sc.Start}

law scan_cursor_keeps_its_order:
  for +o: Sc.Order
  for +fallback: Sc.Order
  {order_of(Sc.start(None{}, Some{Sc.Cursor{Sc.SafeAfter{}, mark_of(o)}}, fallback)) == Some{o} : Maybe<&2, Sc.Order>} &
  {order_of(Sc.start(Some{o}, Some{Sc.Cursor{Sc.SafeAfter{}, mark_of(o)}}, fallback)) == Some{o} : Maybe<&2, Sc.Order>}

law scan_id_exact:
  for c: Maybe<&2, Sc.After>
  {Sc.cursor_id(c) == id_spec(c) : Sc.Id}

law scan_start_example:
  {Sc.start(Some{Sc.Desc{}}, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.AscMark{}}}, Sc.Asc{}) == Sc.Refuse{"The cursor continues a ascending scan; the query asks for descending"} : Sc.Start} &
  {Sc.start(None{}, Some{Sc.Cursor{Sc.SafeAfter{}, Sc.NoMark{}}}, Sc.Desc{}) == Sc.Begin{Sc.Desc{}, True{}} : Sc.Start} &
  {Sc.start(Some{Sc.Asc{}}, None{}, Sc.Desc{}) == Sc.Begin{Sc.Asc{}, False{}} : Sc.Start}

def spell_order(o: Sc.Order, rest: String) -> String:
  match o:
    case Sc.Asc{}:
      Wr.put_nat(0n, rest)
    case Sc.Desc{}:
      Wr.put_nat(1n, rest)

def spell_asked(m: Maybe<&2, Sc.Order>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{o}:
      match o:
        case Sc.Asc{}:
          Wr.put_nat(1n, rest)
        case Sc.Desc{}:
          Wr.put_nat(2n, rest)

def spell_after(a: Sc.After, rest: String) -> String:
  match a:
    case Sc.NoAfter{}:
      Wr.put_nat(0n, rest)
    case Sc.BadAfter{}:
      Wr.put_nat(1n, rest)
    case Sc.SafeAfter{}:
      Wr.put_nat(2n, rest)

def spell_mark(m: Sc.Mark, rest: String) -> String:
  match m:
    case Sc.NoMark{}:
      Wr.put_nat(0n, rest)
    case Sc.AscMark{}:
      Wr.put_nat(1n, rest)
    case Sc.DescMark{}:
      Wr.put_nat(2n, rest)
    case Sc.BadMark{}:
      Wr.put_nat(3n, rest)

def spell_cursor(m: Maybe<&2, Sc.Cursor>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{k}:
      match k:
        case Sc.Cursor{a, mk}:
          Wr.put_nat(1n, spell_after(a, spell_mark(mk, rest)))

def spell_id_cursor(m: Maybe<&2, Sc.After>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{a}:
      Wr.put_nat(1n, spell_after(a, rest))

def spell_req(q: FSc.Req, rest: String) -> String:
  match q:
    case FSc.QStart{asked, c, f}:
      Wr.put_nat(0n, spell_asked(asked, spell_cursor(c, spell_order(f, rest))))
    case FSc.QId{c}:
      Wr.put_nat(1n, spell_id_cursor(c, rest))

def spell_start(x: Sc.Start) -> String:
  match x:
    case Sc.Begin{o, a}:
      Wr.put_nat(0n, spell_order(o, Wr.put_bool(a, "")))
    case Sc.Refuse{t}:
      Wr.put_nat(1n, Wr.put_str(t, ""))

def spell_id(x: Sc.Id) -> String:
  match x:
    case Sc.NoId{}:
      Wr.put_nat(0n, "")
    case Sc.UseId{}:
      Wr.put_nat(1n, "")
    case Sc.RefuseId{t}:
      Wr.put_nat(2n, Wr.put_str(t, ""))

def spell_reply(q: FSc.Req) -> String:
  match q:
    case FSc.QStart{asked, c, f}:
      spell_start(Sc.start(asked, c, f))
    case FSc.QId{c}:
      spell_id(Sc.cursor_id(c))

law scan_ffi_answers:
  for +q: FSc.Req
  {FSc.ffi(spell_req(q, "")) == spell_reply(q) : String}

law scan_ffi_exact:
  for +x: String
  for ok: {LawsBase.wire_opens_err(FSc.ffi(x)) == False{} : Bool}
  exs q: FSc.Req
  {x == spell_req(q, "") : String}

law scan_ffi_left_over:
  for +q: FSc.Req
  for +h: Char
  for +t: String
  {FSc.ffi(spell_req(q, SCon{h, t})) == Wr.err("scan: input left after the request") : String}

law scan_ffi_example:
  {FSc.ffi("1,1,1,") == "2,22,Invalid storage cursor" : String} &
  {FSc.ffi("0,0,1,2,0,1,") == "0,1,T" : String} &
  {FSc.ffi("0,0,1,2,4,1,") == Wr.err("scan: malformed request") : String} &
  {FSc.ffi("2,") == Wr.err("scan: malformed request") : String}

law scan_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FSc.ffi(s), Wr.err("scan: malformed request")) == False{} : Bool}
  exs q: FSc.Req
  exs rest: String
  {s == spell_req(q, rest) : String}
