import Base
import ../bend/ai_text.bend as T
import ../bend/ffi_ai_text.bend as FT
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./model_name.bend as ModelName

def sp_is(x: Char, k: U32) -> Bool:
  U32.is_eq(Char.to_u32(x), k)

def sp_digs(d: String) -> Bool:
  match d:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(ModelName.sp_digit(x), ModelName.sp_digits(t))

def sp_no_dig(r: String) -> Bool:
  match r:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.not(ModelName.sp_digit(x))

def sp_gem(live: Bool) -> String:
  match live:
    case True{}:
      "gemini-live-"
    case False{}:
      "gemini-"

def sp_last_slash(a: String, e: Bool) -> Bool:
  match a:
    case SNil{}:
      e
    case SCon{x, t}:
      sp_last_slash(t, sp_is(x, 47))

def sp_part_end(b: String) -> Bool:
  match b:
    case SNil{}:
      True{}
    case SCon{x, t}:
      sp_is(x, 47)

def sp_beta(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      ""
    case Some{e}:
      String.append("beta", e)

def sp_beta_ok(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{e}:
      ModelName.sp_digits(e)

def sp_cat(cs: List<&2, String>) -> String:
  match cs:
    case Nil{}:
      SNil{}
    case c <> more:
      String.append(c, sp_cat(more))

def sp_semi(x: Char) -> Bool:
  sp_is(x, 59)

def sp_lt(+x: Char) -> Bool:
  Bool.or(sp_is(x, 10), Bool.or(sp_is(x, 13), Bool.or(sp_is(x, 8232), sp_is(x, 8233))))

def sp_no_semi(m: String) -> Bool:
  match m:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Bool.not(sp_semi(x)), sp_no_semi(t))

def sp_mime(m: String) -> Bool:
  match m:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(Bool.not(sp_semi(x)), sp_no_semi(t))

def sp_no_lt(d: String) -> Bool:
  match d:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Bool.not(sp_lt(x)), sp_no_lt(t))

def sp_body(d: String) -> Bool:
  match d:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(Bool.not(sp_lt(x)), sp_no_lt(t))

def sp_data(m: String, d: String) -> String:
  String.append("data:", String.append(m, String.append(";base64,", d)))

def sp_cr(x: Char) -> Bool:
  sp_is(x, 13)

def sp_lf(x: Char) -> Bool:
  sp_is(x, 10)

def sp_brk(j: Nat) -> String:
  match j:
    case 0n:
      "\r\n"
    case 1n:
      "\r"
    case 2n+k:
      "\n"

def sp_no_lf(r: String) -> Bool:
  match r:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.not(sp_lf(x))

def sp_whole(j: Nat, r: String) -> Bool:
  match j:
    case 0n:
      True{}
    case 1n:
      sp_no_lf(r)
    case 2n+k:
      True{}

def sp_span_len(j1: Nat, j2: Nat) -> Nat:
  Nat.add(String.length(sp_brk(j1)), String.length(sp_brk(j2)))

def sp_after.lf(lf: Bool, y: Char, w: String) -> Maybe<&2, String>:
  match lf:
    case True{}:
      Some{w}
    case False{}:
      Some{SCon{y, w}}

def sp_after.at(cr: Bool, lf: Bool, t: String) -> Maybe<&2, String>:
  match cr:
    case True{}:
      match t:
        case SNil{}:
          Some{SNil{}}
        case SCon{+y, w}:
          sp_after.lf(sp_lf(y), y, w)
    case False{}:
      match lf:
        case True{}:
          Some{t}
        case False{}:
          None{}

def sp_after(u: String) -> Maybe<&2, String>:
  match u:
    case SNil{}:
      None{}
    case SCon{+x, t}:
      sp_after.at(sp_cr(x), sp_lf(x), t)

def sp_opens(v: String) -> Bool:
  match v:
    case SNil{}:
      False{}
    case SCon{+x, t}:
      Bool.or(sp_cr(x), sp_lf(x))

def sp_bnd_on(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{v}:
      sp_opens(v)

def sp_bnd_at(u: String) -> Bool:
  sp_bnd_on(sp_after(u))

def sp_clear(a: String, +t: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{x, +rest}:
      Bool.and(Bool.not(sp_bnd_at(SCon{x, String.append(rest, t)})), sp_clear(rest, t))

def sp_plain(a: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{+x, t}:
      Bool.and(Bool.not(Bool.or(sp_cr(x), sp_lf(x))), sp_plain(t))

def sp_w_req(q: FT.Req, rest: String) -> String:
  match q:
    case FT.QMajor{x}:
      Wr.put_nat(0n, Wr.put_str(x, rest))
    case FT.QApi{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))
    case FT.QData{cs}:
      Wr.put_nat(2n, LawsBase.wire_spell_strs(cs, rest))
    case FT.QBound{x}:
      Wr.put_nat(3n, Wr.put_str(x, rest))
    case FT.QLines{x}:
      Wr.put_nat(4n, Wr.put_str(x, rest))

def sp_w_mstr(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, ""))

def sp_w_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, ""))

def sp_w_span(m: Maybe<&2, T.Span>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{p}:
      match p:
        case T.Span{i, l}:
          Wr.put_nat(1n, Wr.put_nat(i, Wr.put_nat(l, "")))

def sp_w_reply(q: FT.Req) -> String:
  match q:
    case FT.QMajor{x}:
      sp_w_mstr(T.gemini_major(x))
    case FT.QApi{x}:
      Wr.put_bool(T.api_version(x), "")
    case FT.QData{cs}:
      sp_w_mnat(T.data_url(cs))
    case FT.QBound{x}:
      sp_w_span(T.event_boundary(x))
    case FT.QLines{x}:
      LawsBase.wire_spell_strs(T.lines(x), "")

def sp_fit_req(q: FT.Req) -> Bool:
  match q:
    case FT.QMajor{x}:
      LawsBase.wire_fits(String.length(x))
    case FT.QApi{x}:
      LawsBase.wire_fits(String.length(x))
    case FT.QData{cs}:
      LawsBase.wire_strs_fit(cs)
    case FT.QBound{x}:
      LawsBase.wire_fits(String.length(x))
    case FT.QLines{x}:
      LawsBase.wire_fits(String.length(x))

law ai_major_complete:
  for +live: Bool
  for +d: String
  for +rest: String
  for hd: {sp_digs(d) == True{} : Bool}
  for hr: {sp_no_dig(rest) == True{} : Bool}
  {T.gemini_major(String.append(sp_gem(live), String.append(d, rest))) == Some{d} : Maybe<&2, String>}

law ai_major_sound:
  for +id: String
  for +d: String
  for h: {T.gemini_major(id) == Some{d} : Maybe<&2, String>}
  exs live: Bool
  exs rest: String
  {id == String.append(sp_gem(live), String.append(d, rest)) : String} & ({sp_digs(d) == True{} : Bool} & {sp_no_dig(rest) == True{} : Bool})

law ai_major_example:
  {[T.gemini_major("gemini-2.5-pro"), T.gemini_major("gemini-live-3x"), T.gemini_major("gemini-x"), T.gemini_major("gemini-12"), T.gemini_major("gemini-live-"), T.gemini_major("gemini2"), T.gemini_major("xgemini-2")] == [Some{"2"}, Some{"3"}, None{}, Some{"12"}, None{}, None{}, None{}] : List<&2, Maybe<&2, String>>}

law ai_api_complete:
  for +a: String
  for +d: String
  for +m: Maybe<&2, String>
  for +b: String
  for ha: {sp_last_slash(a, True{}) == True{} : Bool}
  for hd: {sp_digs(d) == True{} : Bool}
  for hm: {sp_beta_ok(m) == True{} : Bool}
  for hb: {sp_part_end(b) == True{} : Bool}
  {T.api_version(String.append(a, String.append("v", String.append(d, String.append(sp_beta(m), b))))) == True{} : Bool}

law ai_api_sound:
  for +s: String
  for h: {T.api_version(s) == True{} : Bool}
  exs a: String
  exs d: String
  exs m: Maybe<&2, String>
  exs b: String
  {s == String.append(a, String.append("v", String.append(d, String.append(sp_beta(m), b)))) : String} & ({sp_last_slash(a, True{}) == True{} : Bool} & ({sp_digs(d) == True{} : Bool} & ({sp_beta_ok(m) == True{} : Bool} & {sp_part_end(b) == True{} : Bool})))

law ai_api_example:
  {[T.api_version("/v1beta/models"), T.api_version("/v1beta2"), T.api_version("/vbeta"), T.api_version("/v1x/"), T.api_version("v2"), T.api_version("a/v1/b"), T.api_version("/v1beta2x"), T.api_version("xv1"), T.api_version("")] == [True{}, True{}, False{}, False{}, True{}, True{}, False{}, False{}, False{}] : List<&2, Bool>}

law ai_data_complete:
  for +cs: List<&2, String>
  for +m: String
  for +d: String
  for hc: {sp_cat(cs) == sp_data(m, d) : String}
  for hm: {sp_mime(m) == True{} : Bool}
  for hd: {sp_body(d) == True{} : Bool}
  {T.data_url(cs) == Some{String.length(m)} : Maybe<&2, Nat>}

law ai_data_sound:
  for +cs: List<&2, String>
  for +n: Nat
  for h: {T.data_url(cs) == Some{n} : Maybe<&2, Nat>}
  exs m: String
  exs d: String
  {sp_cat(cs) == sp_data(m, d) : String} & ({sp_mime(m) == True{} : Bool} & ({sp_body(d) == True{} : Bool} & {String.length(m) == n : Nat}))

law ai_data_example:
  {[T.data_url(["data:image/png;base64,QUJD"]), T.data_url(["data:;base64,QQ"]), T.data_url(["data:a;base64,Q\nQ"]), T.data_url(["da", "ta:a;b", "ase64,", "Q"]), T.data_url(["data:a;base64,"]), T.data_url([]), T.data_url([String.append("data:", SCon{Chr{233}, ";base64,QQ"})]), T.data_url(["data:a;b;base64,Q"]), T.data_url(["xdata:a;base64,Q"]), T.data_url(["data:a;base64,Q\r"]), T.data_url([String.append("data:a;base64,Q", SCon{Chr{8232}, ""})]), T.data_url([String.append("data:a;base64,Q", SCon{Chr{8233}, ""})]), T.data_url([String.append("data:a;base64,Q", SCon{Chr{14}, ""})])] == [Some{9n}, None{}, None{}, Some{1n}, None{}, None{}, Some{1n}, None{}, None{}, None{}, None{}, None{}, Some{1n}] : List<&2, Maybe<&2, Nat>>}

law ai_boundary_first:
  for +a: String
  for +j1: Nat
  for +j2: Nat
  for +r: String
  for hw1: {sp_whole(j1, String.append(sp_brk(j2), r)) == True{} : Bool}
  for hw2: {sp_whole(j2, r) == True{} : Bool}
  for ha: {sp_clear(a, String.append(sp_brk(j1), String.append(sp_brk(j2), r))) == True{} : Bool}
  {T.event_boundary(String.append(a, String.append(sp_brk(j1), String.append(sp_brk(j2), r)))) == Some{T.Span{String.length(a), sp_span_len(j1, j2)}} : Maybe<&2, T.Span>}

law ai_boundary_sound:
  for +s: String
  for +i: Nat
  for +l: Nat
  for h: {T.event_boundary(s) == Some{T.Span{i, l}} : Maybe<&2, T.Span>}
  exs a: String
  exs j1: Nat
  exs j2: Nat
  exs r: String
  {s == String.append(a, String.append(sp_brk(j1), String.append(sp_brk(j2), r))) : String} & ({sp_whole(j1, String.append(sp_brk(j2), r)) == True{} : Bool} & ({sp_whole(j2, r) == True{} : Bool} & ({sp_clear(a, String.append(sp_brk(j1), String.append(sp_brk(j2), r))) == True{} : Bool} & {(String.length(a), sp_span_len(j1, j2)) == (i, l) : Nat & Nat})))

law ai_boundary_none:
  for +s: String
  for h: {sp_clear(s, "") == True{} : Bool}
  {T.event_boundary(s) == None{} : Maybe<&2, T.Span>}

law ai_boundary_example:
  {[T.event_boundary("\r\n\r"), T.event_boundary("\r\n"), T.event_boundary("a\n\r\nb"), T.event_boundary("\r\n\r\n"), T.event_boundary("x\r\ry"), T.event_boundary("\n\n"), T.event_boundary("\r\r\n"), T.event_boundary("a\rb\nc"), T.event_boundary(""), T.event_boundary("x\r")] == [Some{T.Span{0n, 3n}}, None{}, Some{T.Span{1n, 3n}}, Some{T.Span{0n, 4n}}, Some{T.Span{1n, 2n}}, Some{T.Span{0n, 2n}}, Some{T.Span{0n, 3n}}, None{}, None{}, None{}] : List<&2, Maybe<&2, T.Span>>}

law ai_lines_break:
  for +a: String
  for +j: Nat
  for +b: String
  for ha: {sp_plain(a) == True{} : Bool}
  for hw: {sp_whole(j, b) == True{} : Bool}
  {T.lines(String.append(a, String.append(sp_brk(j), b))) == a <> T.lines(b) : List<&2, String>}

law ai_lines_plain:
  for +a: String
  for ha: {sp_plain(a) == True{} : Bool}
  {T.lines(a) == [a] : List<&2, String>}

law ai_lines_example:
  {[T.lines("a\r\nb\rc\n"), T.lines(""), T.lines("\r\r\n"), T.lines("a\n\rb"), T.lines("\r\n\n"), T.lines("\na")] == [["a", "b", "c", ""], [""], ["", "", ""], ["a", "", "b"], ["", "", ""], ["", "a"]] : List<&2, List<&2, String>>}

law ai_text_entry_decides:
  for +q: FT.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FT.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law ai_text_entry_left_over:
  for +q: FT.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FT.ffi(sp_w_req(q, rest)) == Wr.err("ai_text: malformed request") : String}

law ai_text_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FT.ffi(s)) == False{} : Bool}
  exs q: FT.Req
  {(s, (sp_fit_req(q), FT.ffi(s))) == (sp_w_req(q, ""), (True{}, sp_w_reply(q))) : String & (Bool & String)}

law ai_text_entry_unknown_request:
  for +n: Nat
  for +rest: String
  {FT.ffi(Wr.put_nat(5n+n, rest)) == Wr.err("ai_text: malformed request") : String}

law ai_text_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FT.ffi(s), Wr.err("ai_text: malformed request")) == False{} : Bool}
  exs q: FT.Req
  exs rest: String
  {(s, sp_fit_req(q)) == (sp_w_req(q, rest), True{}) : String & Bool}

law ai_text_entry_example:
  {[FT.ffi("0,14,gemini-2.5-pro"), FT.ffi("0,8,gemini-x"), FT.ffi("1,8,/v1beta2"), FT.ffi("2,2,5,data:11,a;base64,QQ"), FT.ffi("2,1,1,x"), FT.ffi("3,5,a\n\r\nb"), FT.ffi("3,2,\r\n"), FT.ffi("4,4,a\r\nb"), FT.ffi("5,"), FT.ffi("0,1,ab")] == ["1,1,2", "0,", "T", "1,1,", "0,", "1,1,3,", "0,", "2,1,a1,b", Wr.err("ai_text: malformed request"), Wr.err("ai_text: malformed request")] : List<&2, String>}

law ai_text_entry_premises_witness:
  {(sp_fit_req(FT.QMajor{"x"}), FT.ffi("")) == (True{}, Wr.err("ai_text: malformed request")) : Bool & String}
