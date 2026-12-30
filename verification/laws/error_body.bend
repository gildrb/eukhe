import Base
import ../bend/error_body.bend as Eb
import ../bend/ffi_error_body.bend as FEb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_in(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def sp_ws(c: Char) -> Bool:
  +x = Char.to_u32(c)
  Bool.or(sp_in(x, 9, 13), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(sp_in(x, 8192, 8202), Bool.or(sp_in(x, 8232, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), Bool.or(U32.is_eq(x, 12288), U32.is_eq(x, 65279))))))))))

def sp_all_ws(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sp_ws(c), sp_all_ws(t))

def sp_ends_ws(t: String, c: Char) -> Bool:
  match t:
    case SNil{}:
      sp_ws(c)
    case SCon{d, u}:
      sp_ends_ws(u, d)

def sp_solid(t: String) -> Bool:
  match t:
    case SNil{}:
      False{}
    case SCon{+c, +u}:
      Bool.and(Bool.not(sp_ws(c)), Bool.not(sp_ends_ws(u, c)))

def sp_pairs.at(astral: Bool, n: Nat) -> Nat:
  match astral:
    case True{}:
      1n+n
    case False{}:
      n

def sp_pairs(s: String) -> Nat:
  match s:
    case SNil{}:
      0n
    case SCon{c, t}:
      sp_pairs.at(U32.is_lt(65535, Char.to_u32(c)), sp_pairs(t))

def sp_units(+s: String) -> Nat:
  Nat.add(String.length(s), sp_pairs(s))

def sp_text(p: Eb.Probe) -> Maybe<&2, String>:
  match p:
    case Eb.PText{x}:
      Some{x}
    case Eb.PNone{}:
      None{}
    case Eb.PObj{x}:
      None{}

def sp_object(p: Eb.Probe) -> Maybe<&2, String>:
  match p:
    case Eb.PObj{x}:
      Some{x}
    case Eb.PNone{}:
      None{}
    case Eb.PText{x}:
      None{}

def sp_any(p: Eb.Probe) -> Maybe<&2, String>:
  match p:
    case Eb.PText{x}:
      Some{x}
    case Eb.PObj{x}:
      Some{x}
    case Eb.PNone{}:
      None{}

def sp_first(ms: List<&2, Maybe<&2, String>>) -> Maybe<&2, String>:
  match ms:
    case Nil{}:
      None{}
    case m <> t:
      match m:
        case Some{x}:
          Some{x}
        case None{}:
          sp_first(t)

def sp_places(b: Eb.Probe, e: Eb.Probe, r: Eb.Probe) -> List<&2, Maybe<&2, String>>:
  [sp_text(b), sp_object(e), sp_any(r)]

def sp_body_of(m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      Eb.body(Eb.PText{x}, Eb.PNone{}, Eb.PNone{})

def sp_label(p: Maybe<&2, String>, s: String) -> String:
  match p:
    case Some{q}:
      String.concat([q, " (", s, ")"])
    case None{}:
      s

def sp_shows_body(c: Bool, st: Maybe<&2, String>, b: Maybe<&2, String>) -> Bool:
  match c st b:
    case False{} Some{s} Some{x}:
      True{}
    case False{} Some{s} None{}:
      False{}
    case False{} None{} _:
      False{}
    case True{} _ _:
      False{}

def sp_lead(p: Maybe<&2, String>, st: Maybe<&2, String>) -> String:
  match p st:
    case Some{q} Some{s}:
      String.concat([q, " (", s, "): "])
    case Some{q} None{}:
      ""
    case None{} _:
      ""

def sp_w_mstr(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))

def sp_w_probe(p: Eb.Probe, rest: String) -> String:
  match p:
    case Eb.PNone{}:
      Wr.put_nat(0n, rest)
    case Eb.PText{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))
    case Eb.PObj{x}:
      Wr.put_nat(2n, Wr.put_str(x, rest))

def sp_w_req(q: FEb.Req, rest: String) -> String:
  match q:
    case FEb.QBody{b, e, r}:
      Wr.put_nat(0n, sp_w_probe(b, sp_w_probe(e, sp_w_probe(r, rest))))
    case FEb.QShow{c, st, b, p, m}:
      Wr.put_nat(1n, Wr.put_bool(c, sp_w_mstr(st, sp_w_mstr(b, sp_w_mstr(p, Wr.put_str(m, rest))))))
    case FEb.QTruncate{t, cap}:
      Wr.put_nat(2n, Wr.put_str(t, Wr.put_nat(cap, rest)))

def sp_w_reply(q: FEb.Req) -> String:
  match q:
    case FEb.QBody{b, e, r}:
      sp_w_mstr(Eb.body(b, e, r), "")
    case FEb.QShow{c, st, b, p, m}:
      Wr.put_str(Eb.show(c, st, b, p, m), "")
    case FEb.QTruncate{t, cap}:
      Wr.put_str(Eb.truncate(t, cap), "")

def sp_fit_mstr(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      LawsBase.wire_fits(String.length(x))

def sp_fit_probe(p: Eb.Probe) -> Bool:
  match p:
    case Eb.PNone{}:
      True{}
    case Eb.PText{x}:
      LawsBase.wire_fits(String.length(x))
    case Eb.PObj{x}:
      LawsBase.wire_fits(String.length(x))

def sp_fit_req(q: FEb.Req) -> Bool:
  match q:
    case FEb.QBody{b, e, r}:
      Bool.and(sp_fit_probe(b), Bool.and(sp_fit_probe(e), sp_fit_probe(r)))
    case FEb.QShow{c, st, b, p, m}:
      Bool.and(sp_fit_mstr(st), Bool.and(sp_fit_mstr(b), Bool.and(sp_fit_mstr(p), LawsBase.wire_fits(String.length(m)))))
    case FEb.QTruncate{t, cap}:
      Bool.and(LawsBase.wire_fits(String.length(t)), LawsBase.wire_fits(cap))

law error_body_first:
  for +b: Eb.Probe
  for +e: Eb.Probe
  for +r: Eb.Probe
  {Eb.body(b, e, r) == sp_body_of(sp_first(sp_places(b, e, r))) : Maybe<&2, String>}

law error_body_trimmed:
  for +p: String
  for +t: String
  for +q: String
  for hp: {sp_all_ws(p) == True{} : Bool}
  for hq: {sp_all_ws(q) == True{} : Bool}
  for ht: {sp_solid(t) == True{} : Bool}
  {Eb.body(Eb.PText{String.append(p, String.append(t, q))}, Eb.PNone{}, Eb.PNone{}) == Some{Eb.truncate(t, 4000n)} : Maybe<&2, String>}

law error_body_blank:
  for +x: String
  for hx: {sp_all_ws(x) == True{} : Bool}
  {Eb.body(Eb.PText{x}, Eb.PNone{}, Eb.PNone{}) == None{} : Maybe<&2, String>}

law error_body_cut_within:
  for +text: String
  for +cap: Nat
  for h: {Nat.is_le(sp_units(text), cap) == True{} : Bool}
  {Eb.truncate(text, cap) == text : String}

law error_body_cut_over:
  for +kept: String
  for +c: Char
  for +rest: String
  for +cap: Nat
  for hk: {Nat.is_le(sp_units(kept), cap) == True{} : Bool}
  for hc: {Nat.is_lt(cap, sp_units(String.append(kept, SCon{c, SNil{}}))) == True{} : Bool}
  {Eb.truncate(String.append(kept, SCon{c, rest}), cap) == String.concat([kept, "... [truncated ", Nat.show(Nat.sub(sp_units(String.append(kept, SCon{c, rest})), cap)), " chars]"]) : String}

law error_body_show_body:
  for +s: String
  for +x: String
  for +p: Maybe<&2, String>
  for +m: String
  {Eb.show(False{}, Some{s}, Some{x}, p, m) == String.concat([sp_label(p, s), ": ", x]) : String}

law error_body_show_message:
  for +c: Bool
  for +st: Maybe<&2, String>
  for +b: Maybe<&2, String>
  for +p: Maybe<&2, String>
  for +m: String
  for h: {sp_shows_body(c, st, b) == False{} : Bool}
  {Eb.show(c, st, b, p, m) == String.append(sp_lead(p, st), m) : String}

law error_body_example:
  {([Eb.body(Eb.PText{" w "}, Eb.PObj{"{x}"}, Eb.PNone{}), Eb.body(Eb.PObj{"{y}"}, Eb.PObj{"{x}"}, Eb.PNone{}), Eb.body(Eb.PNone{}, Eb.PText{"t"}, Eb.PText{"b"}), Eb.body(Eb.PNone{}, Eb.PNone{}, Eb.PNone{}), Eb.body(Eb.PText{SCon{Chr{65279}, SCon{'a', SCon{Chr{133}, SNil{}}}}}, Eb.PNone{}, Eb.PNone{}), Eb.body(Eb.PText{" \n"}, Eb.PObj{"{x}"}, Eb.PNone{})], [Eb.truncate("abcdef", 3n), Eb.truncate("abc", 3n), Eb.truncate(SCon{Chr{128512}, "ab"}, 2n), Eb.truncate(SCon{'a', SCon{Chr{128512}, SNil{}}}, 2n), Eb.show(False{}, Some{"403"}, Some{"x"}, Some{"P"}, "m"), Eb.show(False{}, Some{"403"}, Some{"x"}, None{}, "m"), Eb.show(True{}, Some{"403"}, Some{"x"}, Some{"P"}, "m"), Eb.show(True{}, None{}, None{}, Some{"P"}, "m")]) == ([Some{"w"}, Some{"{x}"}, Some{"b"}, None{}, Some{SCon{'a', SCon{Chr{133}, SNil{}}}}, None{}], ["abc... [truncated 3 chars]", "abc", SCon{Chr{128512}, "... [truncated 2 chars]"}, "a... [truncated 1 chars]", "P (403): x", "403: x", "P (403): m", "m"]) : List<&2, Maybe<&2, String>> & List<&2, String>}

law error_body_entry_answers:
  for +q: FEb.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FEb.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law error_body_entry_reads:
  for +q: FEb.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FEb.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FEb.Req>}

law error_body_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FEb.ffi(s)) == False{} : Bool}
  exs r: FEb.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law error_body_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FEb.ffi(s)) == True{} : Bool}
  {FEb.ffi(s) == Wr.err("error_body: malformed request") : String}

law error_body_entry_example:
  {[FEb.ffi("0,1,2, 22,3,{a}0,"), FEb.ffi("0,0,2,3,{a}0,"), FEb.ffi("1,F1,3,4031,1,x1,1,P1,m"), FEb.ffi("2,6,abcdef3,"), FEb.ffi("0,3,0,0,"), FEb.ffi("2,1,a3,x")] == ["1,1,2", "1,3,{a}", "10,P (403): x", "26,abc... [truncated 3 chars]", Wr.err("error_body: malformed request"), Wr.err("error_body: malformed request")] : List<&2, String>}
