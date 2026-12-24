import Base
import ../bend/redirect_input.bend as Ri
import ../bend/ffi_redirect_input.bend as FRi
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ri_in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), ri_in(x, rest))

def ri_ws() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def ri_space(c: Char) -> Bool:
  ri_in(Char.to_u32(c), ri_ws())

def ri_zero_width(c: Char) -> Bool:
  ri_in(Char.to_u32(c), [8203, 8204, 8205, 8288, 65279])

def ri_wrapper(c: Char) -> Bool:
  ri_in(Char.to_u32(c), [34, 39, 96, 60, 62, 8220, 8221, 8216, 8217])

def ri_noise(+c: Char) -> Bool:
  Bool.or(ri_space(c), ri_zero_width(c))

def ri_quiet(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(ri_noise(c)), ri_quiet(t))

def ri_wrap_first(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      ri_wrapper(c)

def ri_marks() -> List<&2, U32>:
  [37, 43, 38, 61, 35, 63, 47]

def ri_plain_char(+c: Char) -> Bool:
  Bool.not(Bool.or(ri_noise(c), Bool.or(ri_wrapper(c), ri_in(Char.to_u32(c), ri_marks()))))

def ri_plain(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ri_plain_char(c), ri_plain(t))

def ri_value(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      ri_plain(SCon{c, t})

def ri_lacks(s: String, +x: U32) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(U32.is_eq(Char.to_u32(c), x)), ri_lacks(t, x))

def ri_slashes(n: Nat) -> String:
  match n:
    case 0n:
      SNil{}
    case 1n+m:
      SCon{'/', ri_slashes(m)}

def ri_spaces(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ri_space(c), ri_spaces(t))

def ri_dots(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Char.is_eq(c, '.'), ri_dots(t))

def ri_space_first(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      ri_space(c)

def ri_dot_first(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Char.is_eq(c, '.')

def ri_notice_of(r: String) -> String:
  String.append("Login did not complete: ", String.append(r, ". Paste the address again, or open the login link again and sign in."))

def ri_w_ms(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))

def ri_w_fail(f: Ri.Fail, rest: String) -> String:
  match f:
    case Ri.FMissing{}:
      Wr.put_nat(0n, rest)
    case Ri.FMismatch{}:
      Wr.put_nat(1n, rest)
    case Ri.FProvider{e, d}:
      Wr.put_nat(2n, Wr.put_str(e, ri_w_ms(d, rest)))

def ri_w_answer(a: Ri.Answer) -> String:
  match a:
    case Ri.Pasted{c, m}:
      Wr.put_nat(0n, Wr.put_str(c, ri_w_ms(m, "")))
    case Ri.Failed{f}:
      Wr.put_nat(1n, ri_w_fail(f, ""))

def ri_w_req(q: FRi.Req, rest: String) -> String:
  match q:
    case FRi.QClean{x}:
      Wr.put_nat(0n, Wr.put_str(x, rest))
    case FRi.QParse{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))
    case FRi.QVerify{c, m, e}:
      Wr.put_nat(2n, Wr.put_str(c, ri_w_ms(m, Wr.put_str(e, rest))))
    case FRi.QText{f}:
      Wr.put_nat(3n, ri_w_fail(f, rest))
    case FRi.QNotice{x}:
      Wr.put_nat(4n, Wr.put_str(x, rest))

def ri_w_reply(q: FRi.Req) -> String:
  match q:
    case FRi.QClean{x}:
      Wr.put_str(Ri.clean(x), "")
    case FRi.QParse{x}:
      ri_w_answer(Ri.parse(x))
    case FRi.QVerify{c, m, e}:
      ri_w_answer(Ri.verify(c, m, e))
    case FRi.QText{f}:
      Wr.put_str(Ri.text(f), "")
    case FRi.QNotice{x}:
      Wr.put_str(Ri.notice(x), "")

def ri_fit_str(s: String) -> Bool:
  LawsBase.wire_fits(String.length(s))

def ri_fit_ms(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      ri_fit_str(x)

def ri_fit_fail(f: Ri.Fail) -> Bool:
  match f:
    case Ri.FMissing{}:
      True{}
    case Ri.FMismatch{}:
      True{}
    case Ri.FProvider{e, d}:
      Bool.and(ri_fit_str(e), ri_fit_ms(d))

def ri_fit_req(q: FRi.Req) -> Bool:
  match q:
    case FRi.QClean{x}:
      ri_fit_str(x)
    case FRi.QParse{x}:
      ri_fit_str(x)
    case FRi.QVerify{c, m, e}:
      Bool.and(ri_fit_str(c), Bool.and(ri_fit_ms(m), ri_fit_str(e)))
    case FRi.QText{f}:
      ri_fit_fail(f)
    case FRi.QNotice{x}:
      ri_fit_str(x)

law redirect_input_clean_drops_noise:
  for +a: String
  for +x: Char
  for +b: String
  for noise: {ri_noise(x) == True{} : Bool}
  {Ri.clean(String.append(a, SCon{x, b})) == Ri.clean(String.append(a, b)) : String}

law redirect_input_clean_trims_lead:
  for +w: Char
  for +s: String
  for wrap: {ri_wrapper(w) == True{} : Bool}
  {Ri.clean(SCon{w, s}) == Ri.clean(s) : String}

law redirect_input_clean_trims_trail:
  for +s: String
  for +w: Char
  for wrap: {ri_wrapper(w) == True{} : Bool}
  {Ri.clean(String.append(s, SCon{w, SNil{}})) == Ri.clean(s) : String}

law redirect_input_clean_keeps:
  for +x: Char
  for +t: String
  for quiet: {ri_quiet(SCon{x, t}) == True{} : Bool}
  for head: {ri_wrapper(x) == False{} : Bool}
  for last: {ri_wrap_first(String.reverse(SCon{x, t})) == False{} : Bool}
  {Ri.clean(SCon{x, t}) == SCon{x, t} : String}

law redirect_input_parse_ignores_noise:
  for +a: String
  for +x: Char
  for +b: String
  for noise: {ri_noise(x) == True{} : Bool}
  {Ri.parse(String.append(a, SCon{x, b})) == Ri.parse(String.append(a, b)) : Ri.Answer}

law redirect_input_parse_ignores_wrappers:
  for +w1: Char
  for +s: String
  for +w2: Char
  for wrap1: {ri_wrapper(w1) == True{} : Bool}
  for wrap2: {ri_wrapper(w2) == True{} : Bool}
  {Ri.parse(SCon{w1, String.append(s, SCon{w2, SNil{}})}) == Ri.parse(s) : Ri.Answer}

law redirect_input_query:
  for +b: String
  for +c: String
  for +s: String
  for +n: Nat
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  for vs: {ri_value(s) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?code=", String.append(c, String.append("&state=", String.append(s, ri_slashes(n))))))) == Ri.Pasted{c, Some{s}} : Ri.Answer}

law redirect_input_query_no_state:
  for +b: String
  for +c: String
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?code=", c))) == Ri.Pasted{c, None{}} : Ri.Answer}

law redirect_input_query_no_code:
  for +b: String
  for +s: String
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vs: {ri_value(s) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?state=", s))) == Ri.Failed{Ri.FMissing{}} : Ri.Answer}

law redirect_input_first_value:
  for +b: String
  for +c: String
  for +d: String
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  for vd: {ri_value(d) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?code=&code=", String.append(c, String.append("&code=", d))))) == Ri.Pasted{c, None{}} : Ri.Answer}

law redirect_input_plus_space:
  for +b: String
  for +c: String
  for +d: String
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  for vd: {ri_value(d) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?code=", String.append(c, SCon{'+', d})))) == Ri.Pasted{String.append(c, SCon{' ', d}), None{}} : Ri.Answer}

law redirect_input_error_wins:
  for +b: String
  for +c: String
  for +e: String
  for +d: String
  for nq: {ri_lacks(b, 63) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  for ve: {ri_value(e) == True{} : Bool}
  for vd: {ri_value(d) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("?code=", String.append(c, String.append("&error=", String.append(e, String.append("&error_description=", d))))))) == Ri.Failed{Ri.FProvider{e, Some{d}}} : Ri.Answer}

law redirect_input_fragment:
  for +b: String
  for +h: String
  for +c: String
  for +s: String
  for nb: {Bool.and(ri_lacks(b, 58), ri_lacks(b, 63)) == True{} : Bool}
  for nh: {Bool.and(ri_lacks(h, 63), ri_lacks(h, 35)) == True{} : Bool}
  for vc: {ri_value(c) == True{} : Bool}
  for vs: {ri_value(s) == True{} : Bool}
  {Ri.parse(String.append(b, String.append("://", String.append(h, String.append("#code=", String.append(c, String.append("&state=", s))))))) == Ri.Pasted{c, Some{s}} : Ri.Answer}

law redirect_input_bare_query:
  for +c: String
  for +s: String
  for vc: {ri_value(c) == True{} : Bool}
  for vs: {ri_value(s) == True{} : Bool}
  {Ri.parse(String.append("code=", String.append(c, String.append("&state=", s)))) == Ri.Pasted{c, Some{s}} : Ri.Answer}

law redirect_input_pair:
  for +c: String
  for +s: String
  for vc: {ri_value(c) == True{} : Bool}
  for vs: {ri_value(s) == True{} : Bool}
  {Ri.parse(String.append(c, SCon{'#', s})) == Ri.Pasted{c, Some{s}} : Ri.Answer}

law redirect_input_bare_code:
  for +c: String
  for vc: {ri_value(c) == True{} : Bool}
  {Ri.parse(c) == Ri.Pasted{c, None{}} : Ri.Answer}

law redirect_input_verify_none:
  for c: String
  for e: String
  {Ri.verify(c, None{}, e) == Ri.Pasted{c, Some{e}} : Ri.Answer}

law redirect_input_verify_same:
  for c: String
  for +e: String
  {Ri.verify(c, Some{e}, e) == Ri.Pasted{c, Some{e}} : Ri.Answer}

law redirect_input_verify_only_same:
  for +c: String
  for +s: String
  for +e: String
  for +c2: String
  for +m: Maybe<&2, String>
  for ok: {Ri.verify(c, Some{s}, e) == Ri.Pasted{c2, m} : Ri.Answer}
  {(s, (c2, m)) == (e, (c, Some{s})) : String & (String & Maybe<&2, String>)}

law redirect_input_verify_other:
  for c: String
  for +s: String
  for +e: String
  for differ: {String.eq(s, e) == False{} : Bool}
  {Ri.verify(c, Some{s}, e) == Ri.Failed{Ri.FMismatch{}} : Ri.Answer}

law redirect_input_notice_reason:
  for +w1: String
  for +r: String
  for +d: String
  for +w2: String
  for sp1: {ri_spaces(w1) == True{} : Bool}
  for sp2: {ri_spaces(w2) == True{} : Bool}
  for dd: {ri_dots(d) == True{} : Bool}
  for head: {ri_space_first(r) == False{} : Bool}
  for tail: {ri_dot_first(String.reverse(r)) == False{} : Bool}
  for bare: {Bool.and(String.is_empty(d), ri_space_first(String.reverse(r))) == False{} : Bool}
  {Ri.notice(String.append(w1, String.append(r, String.append(d, w2)))) == ri_notice_of(r) : String}

law redirect_input_parse_example:
  {[Ri.parse("h:1/cb?code=a%2Bb%20c&state=s%26t"), Ri.parse("h:1/cb/?code=a&state=s/#_"), Ri.parse("x://h/cb#code=a&state=s"), Ri.parse(" <h:1/cb?x=1&code=a> "), Ri.parse("state=s&code=a"), Ri.parse("  a#s\n"), Ri.parse("`a==`"), Ri.parse("x://h/cb?code=&state=s"), Ri.parse("#s"), Ri.parse("state=s"), Ri.parse("x://h/cb")] == [Ri.Pasted{"a+b c", Some{"s&t"}}, Ri.Pasted{"a", Some{"s"}}, Ri.Pasted{"a", Some{"s"}}, Ri.Pasted{"a", None{}}, Ri.Pasted{"a", Some{"s"}}, Ri.Pasted{"a", Some{"s"}}, Ri.Pasted{"a==", None{}}, Ri.Failed{Ri.FMissing{}}, Ri.Failed{Ri.FMissing{}}, Ri.Failed{Ri.FMissing{}}, Ri.Failed{Ri.FMissing{}}] : List<&2, Ri.Answer>}

law redirect_input_error_example:
  {[Ri.parse("?code=c&error=e&error_description=d+x"), Ri.parse("error=e")] == [Ri.Failed{Ri.FProvider{"e", Some{"d x"}}}, Ri.Failed{Ri.FProvider{"e", None{}}}] : List<&2, Ri.Answer>}

law redirect_input_decode_example:
  {[Ri.parse("code=%E2%82%ac"), Ri.parse("code=%E2%82x%F0"), Ri.parse("code=%ED%A0%80"), Ri.parse("code=%F4%90%80"), Ri.parse("code=%zz%4"), Ri.parse("?co%64e=a+b"), Ri.parse("code=%C3%28%C0")] == [Ri.Pasted{"\u{20AC}", None{}}, Ri.Pasted{"\u{FFFD}x\u{FFFD}", None{}}, Ri.Pasted{"\u{FFFD}\u{FFFD}\u{FFFD}", None{}}, Ri.Pasted{"\u{FFFD}\u{FFFD}\u{FFFD}", None{}}, Ri.Pasted{"%zz%4", None{}}, Ri.Pasted{"a b", None{}}, Ri.Pasted{"\u{FFFD}(\u{FFFD}", None{}}] : List<&2, Ri.Answer>}

law redirect_input_verify_example:
  {[Ri.verify("c", Some{"s"}, "s"), Ri.verify("c", Some{"s"}, "t"), Ri.verify("c", None{}, "t")] == [Ri.Pasted{"c", Some{"s"}}, Ri.Failed{Ri.FMismatch{}}, Ri.Pasted{"c", Some{"t"}}] : List<&2, Ri.Answer>}

law redirect_input_text_example:
  {[Ri.text(Ri.FMissing{}), Ri.text(Ri.FMismatch{}), Ri.text(Ri.FProvider{"e", Some{"d"}}), Ri.text(Ri.FProvider{"e", None{}}), Ri.notice(" x. \n"), Ri.notice("a .")] == ["That address has no authorization code. Paste the full address of the page your browser ended on.", "That address is from a different login attempt (state mismatch). Paste the address from the browser tab this login opened.", "The sign-in page reported an error: e (d). Open the login link again and sign in, then paste the new address.", "The sign-in page reported an error: e. Open the login link again and sign in, then paste the new address.", "Login did not complete: x. Paste the address again, or open the login link again and sign in.", "Login did not complete: a . Paste the address again, or open the login link again and sign in."] : List<&2, String>}

law redirect_input_entry_answers:
  for +q: FRi.Req
  for fit: {ri_fit_req(q) == True{} : Bool}
  {FRi.ffi(ri_w_req(q, "")) == ri_w_reply(q) : String}

law redirect_input_entry_left_over:
  for +q: FRi.Req
  for +c: Char
  for +t: String
  for fit: {ri_fit_req(q) == True{} : Bool}
  {FRi.ffi(ri_w_req(q, SCon{c, t})) == Wr.err("redirect_input: malformed request") : String}

law redirect_input_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRi.ffi(s)) == False{} : Bool}
  exs q: FRi.Req
  {s == ri_w_req(q, "") : String} & {ri_fit_req(q) == True{} : Bool}

law redirect_input_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FRi.ffi(s)) == True{} : Bool}
  {FRi.ffi(s) == Wr.err("redirect_input: malformed request") : String}

law redirect_input_entry_example:
  {[FRi.ffi("1,3,a#b"), FRi.ffi("2,1,c1,1,s1,t"), FRi.ffi("3,2,1,e1,1,d"), FRi.ffi("0,3, x "), FRi.ffi("1,6,code=a"), FRi.ffi("3,3,"), FRi.ffi("2,1,c2,1,s1,t"), FRi.ffi("5,"), FRi.ffi("0,1,ax")] == ["0,1,a1,1,b", "1,1,", "109,The sign-in page reported an error: e (d). Open the login link again and sign in, then paste the new address.", "1,x", "0,1,a0,", Wr.err("redirect_input: malformed request"), Wr.err("redirect_input: malformed request"), Wr.err("redirect_input: malformed request"), Wr.err("redirect_input: malformed request")] : List<&2, String>}

def ri_compact.at(drop: Bool, c: Char, r: String) -> String:
  match drop:
    case True{}:
      r
    case False{}:
      SCon{c, r}

def ri_compact(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      ri_compact.at(Bool.or(ri_space(c), ri_zero_width(c)), c, ri_compact(t))

def ri_unwrap.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ri_unwrap(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ri_unwrap.at(ri_wrapper(c), c, t, ri_unwrap(t))

def ri_clean(s: String) -> String:
  String.reverse(ri_unwrap(String.reverse(ri_unwrap(ri_compact(s)))))

law redirect_input_clean_spec:
  for +s: String
  {Ri.clean(s) == ri_clean(s) : String}

def ri_bad() -> Char:
  Chr{65533}

def ri_bare.state(empty: Bool, f: String) -> Maybe<&2, String>:
  match empty:
    case True{}:
      None{}
    case False{}:
      Some{f}

def ri_find.at(b: Bool, v: String, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      r

def ri_find(+name: String, ps: List<&2, Ri.Param>) -> Maybe<&2, String>:
  match ps:
    case Nil{}:
      None{}
    case p <> rest:
      match p:
        case Ri.Param{n, +v}:
          ri_find.at(Bool.and(String.eq(n, name), Bool.not(String.is_empty(v))), v, ri_find(name, rest))

def ri_get.at(m: Maybe<&2, String>, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      r
    case Some{v}:
      Some{v}

def ri_pend(st: Ri.Pct) -> List<&2, Ri.Piece>:
  match st:
    case Ri.PPlain{}:
      []
    case Ri.PSign{}:
      [Ri.UChar{'%'}]
    case Ri.PDigit{h, v}:
      [Ri.UChar{'%'}, Ri.UChar{h}]

def ri_plain.next(pct: Bool) -> Ri.Pct:
  match pct:
    case True{}:
      Ri.PSign{}
    case False{}:
      Ri.PPlain{}

def ri_digit.next(m: Maybe<&2, U32>, +c: Char) -> Ri.Pct:
  match m:
    case None{}:
      ri_plain.next(Char.is_eq(c, '%'))
    case Some{w}:
      Ri.PPlain{}

def ri_hexv.at(dec: Bool, low: Bool, up: Bool, +x: U32) -> Maybe<&2, U32>:
  match dec:
    case True{}:
      Some{U32.sub(x, 48)}
    case False{}:
      match low:
        case True{}:
          Some{U32.sub(x, 87)}
        case False{}:
          match up:
            case True{}:
              Some{U32.sub(x, 55)}
            case False{}:
              None{}

def ri_within(+x: U32, +lo: U32, +hi: U32) -> Bool:
  Bool.and(U32.is_ge(x, lo), U32.is_le(x, hi))

def ri_hexv(c: Char) -> Maybe<&2, U32>:
  match c:
    case Chr{+x}:
      ri_hexv.at(ri_within(x, 48, 57), ri_within(x, 97, 102), ri_within(x, 65, 70), x)

def ri_sign.next(m: Maybe<&2, U32>, +c: Char) -> Ri.Pct:
  match m:
    case None{}:
      ri_plain.next(Char.is_eq(c, '%'))
    case Some{v}:
      Ri.PDigit{c, v}

def ri_pnext(st: Ri.Pct, +c: Char) -> Ri.Pct:
  match st:
    case Ri.PPlain{}:
      ri_plain.next(Char.is_eq(c, '%'))
    case Ri.PSign{}:
      ri_sign.next(ri_hexv(c), c)
    case Ri.PDigit{h, v}:
      ri_digit.next(ri_hexv(c), c)

def ri_plain.out(pct: Bool, plus: Bool, c: Char) -> List<&2, Ri.Piece>:
  match pct:
    case True{}:
      []
    case False{}:
      match plus:
        case True{}:
          [Ri.UChar{' '}]
        case False{}:
          [Ri.UChar{c}]

def ri_digit.out(m: Maybe<&2, U32>, h: Char, v: U32, +c: Char) -> List<&2, Ri.Piece>:
  match m:
    case None{}:
      Ri.UChar{'%'} <> Ri.UChar{h} <> ri_plain.out(Char.is_eq(c, '%'), Char.is_eq(c, '+'), c)
    case Some{w}:
      [Ri.UByte{U32.add(U32.mul(v, 16), w)}]

def ri_sign.out(m: Maybe<&2, U32>, +c: Char) -> List<&2, Ri.Piece>:
  match m:
    case None{}:
      Ri.UChar{'%'} <> ri_plain.out(Char.is_eq(c, '%'), Char.is_eq(c, '+'), c)
    case Some{v}:
      []

def ri_pout(st: Ri.Pct, +c: Char) -> List<&2, Ri.Piece>:
  match st:
    case Ri.PPlain{}:
      ri_plain.out(Char.is_eq(c, '%'), Char.is_eq(c, '+'), c)
    case Ri.PSign{}:
      ri_sign.out(ri_hexv(c), c)
    case Ri.PDigit{h, v}:
      ri_digit.out(ri_hexv(c), h, v, c)

def ri_units(s: String, +st: Ri.Pct) -> List<&2, Ri.Piece>:
  match s:
    case SNil{}:
      ri_pend(st)
    case SCon{+c, t}:
      List.append(&2, Ri.Piece, ri_pout(st, c), ri_units(t, ri_pnext(st, c)))

def ri_uend(st: Ri.Utf) -> String:
  match st:
    case Ri.UIdle{}:
      SNil{}
    case Ri.UNeed{more, acc, lo, hi}:
      SCon{ri_bad(), SNil{}}

def ri_unext(s: Ri.UStep) -> Ri.Utf:
  match s:
    case Ri.UStep{o, n}:
      n

def ri_uout(s: Ri.UStep) -> String:
  match s:
    case Ri.UStep{o, n}:
      o

def ri_broken(s: Ri.UStep) -> Ri.UStep:
  match s:
    case Ri.UStep{o, n}:
      Ri.UStep{SCon{ri_bad(), o}, n}

def ri_cont.at(more: Nat, +v: U32) -> Ri.UStep:
  match more:
    case 0n:
      Ri.UStep{SCon{Chr{v}, SNil{}}, Ri.UIdle{}}
    case 1n+m:
      Ri.UStep{SNil{}, Ri.UNeed{m, v, 128, 191}}

def ri_lead.four.at(f0: Bool, f1: Bool, f4: Bool, b: U32) -> Ri.UStep:
  match f0:
    case True{}:
      Ri.UStep{SNil{}, Ri.UNeed{2n, 0, 144, 191}}
    case False{}:
      match f1:
        case True{}:
          Ri.UStep{SNil{}, Ri.UNeed{2n, U32.sub(b, 240), 128, 191}}
        case False{}:
          match f4:
            case True{}:
              Ri.UStep{SNil{}, Ri.UNeed{2n, 4, 128, 143}}
            case False{}:
              Ri.UStep{SCon{ri_bad(), SNil{}}, Ri.UIdle{}}

def ri_lead.four(+b: U32) -> Ri.UStep:
  ri_lead.four.at(U32.is_eq(b, 240), ri_within(b, 241, 243), U32.is_eq(b, 244), b)

def ri_lead.three.at(e0: Bool, ed: Bool, e1: Bool, +b: U32) -> Ri.UStep:
  match e0:
    case True{}:
      Ri.UStep{SNil{}, Ri.UNeed{1n, 0, 160, 191}}
    case False{}:
      match ed:
        case True{}:
          Ri.UStep{SNil{}, Ri.UNeed{1n, 13, 128, 159}}
        case False{}:
          match e1:
            case True{}:
              Ri.UStep{SNil{}, Ri.UNeed{1n, U32.sub(b, 224), 128, 191}}
            case False{}:
              ri_lead.four(b)

def ri_lead.three(+b: U32) -> Ri.UStep:
  ri_lead.three.at(U32.is_eq(b, 224), U32.is_eq(b, 237), ri_within(b, 225, 239), b)

def ri_lead.at(ascii: Bool, two: Bool, +b: U32) -> Ri.UStep:
  match ascii:
    case True{}:
      Ri.UStep{SCon{Chr{b}, SNil{}}, Ri.UIdle{}}
    case False{}:
      match two:
        case True{}:
          Ri.UStep{SNil{}, Ri.UNeed{0n, U32.sub(b, 192), 128, 191}}
        case False{}:
          ri_lead.three(b)

def ri_lead(+b: U32) -> Ri.UStep:
  ri_lead.at(U32.is_lt(b, 128), ri_within(b, 194, 223), b)

def ri_cont(ok: Bool, more: Nat, acc: U32, +b: U32) -> Ri.UStep:
  match ok:
    case True{}:
      ri_cont.at(more, U32.add(U32.mul(acc, 64), U32.sub(b, 128)))
    case False{}:
      ri_broken(ri_lead(b))

def ri_ustep(st: Ri.Utf, u: Ri.Piece) -> Ri.UStep:
  match st:
    case Ri.UIdle{}:
      match u:
        case Ri.UChar{c}:
          Ri.UStep{SCon{c, SNil{}}, Ri.UIdle{}}
        case Ri.UByte{+b}:
          ri_lead(b)
    case Ri.UNeed{more, acc, +lo, +hi}:
      match u:
        case Ri.UChar{c}:
          Ri.UStep{SCon{ri_bad(), SCon{c, SNil{}}}, Ri.UIdle{}}
        case Ri.UByte{+b}:
          ri_cont(ri_within(b, lo, hi), more, acc, b)

def ri_utf(us: List<&2, Ri.Piece>, +st: Ri.Utf) -> String:
  match us:
    case Nil{}:
      ri_uend(st)
    case +u <> rest:
      String.append(ri_uout(ri_ustep(st, u)), ri_utf(rest, ri_unext(ri_ustep(st, u))))

def ri_decode(s: String) -> String:
  ri_utf(ri_units(s, Ri.PPlain{}), Ri.UIdle{})

def ri_param(m: Maybe<&2, Ri.Cut>, +s: String) -> Ri.Param:
  match m:
    case None{}:
      Ri.Param{ri_decode(s), SNil{}}
    case Some{x}:
      match x:
        case Ri.Cut{h, u}:
          Ri.Param{ri_decode(h), ri_decode(u)}

def ri_split.at(b: Bool, c: Char, t: String, r: Maybe<&2, Ri.Cut>) -> Maybe<&2, Ri.Cut>:
  match b:
    case True{}:
      Some{Ri.Cut{SNil{}, t}}
    case False{}:
      match r:
        case None{}:
          None{}
        case Some{x}:
          match x:
            case Ri.Cut{h, u}:
              Some{Ri.Cut{SCon{c, h}, u}}

def ri_split(s: String, +sep: Char) -> Maybe<&2, Ri.Cut>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      ri_split.at(Char.is_eq(c, sep), c, t, ri_split(t, sep))

def ri_params.at(empty: Bool, +p: String, r: List<&2, Ri.Param>) -> List<&2, Ri.Param>:
  match empty:
    case True{}:
      r
    case False{}:
      ri_param(ri_split(p, '='), p) <> r

def ri_params.go(ps: List<&2, String>) -> List<&2, Ri.Param>:
  match ps:
    case Nil{}:
      []
    case +p <> rest:
      ri_params.at(String.is_empty(p), p, ri_params.go(rest))

def ri_params(s: String) -> List<&2, Ri.Param>:
  ri_params.go(String.split(s, '&'))

def ri_get(+name: String, cs: List<&2, String>) -> Maybe<&2, String>:
  match cs:
    case Nil{}:
      None{}
    case c <> rest:
      ri_get.at(ri_find(name, ri_params(c)), ri_get(name, rest))

def ri_from_code(m: Maybe<&2, String>, +cs: List<&2, String>) -> Ri.Answer:
  match m:
    case None{}:
      Ri.Failed{Ri.FMissing{}}
    case Some{c}:
      Ri.Pasted{c, ri_get("state", cs)}

def ri_from_error(m: Maybe<&2, String>, +cs: List<&2, String>) -> Ri.Answer:
  match m:
    case Some{e}:
      Ri.Failed{Ri.FProvider{e, ri_get("error_description", cs)}}
    case None{}:
      ri_from_code(ri_get("code", cs), cs)

def ri_from_params(+cs: List<&2, String>) -> Ri.Answer:
  ri_from_error(ri_get("error", cs), cs)

def ri_slashes.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ri_slashes_orig(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ri_slashes.at(Char.is_eq(c, '/'), c, t, ri_slashes_orig(t))

def ri_unslash(s: String) -> String:
  String.reverse(ri_slashes_orig(String.reverse(s)))

def ri_bare.at(in_head: Bool, in_frag: Bool, empty: Bool, h: String, +f: String) -> Ri.Answer:
  match in_head:
    case True{}:
      ri_from_params([ri_unslash(h)])
    case False{}:
      match in_frag:
        case True{}:
          ri_from_params([f])
        case False{}:
          match empty:
            case True{}:
              Ri.Failed{Ri.FMissing{}}
            case False{}:
              Ri.Pasted{h, ri_bare.state(String.is_empty(f), f)}

def ri_key(m: Maybe<&2, Ri.Cut>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      match x:
        case Ri.Cut{+h, u}:
          Bool.or(String.eq(h, "code"), Bool.or(String.eq(h, "state"), String.eq(h, "error")))

def ri_carries.go(ps: List<&2, String>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(ri_key(ri_split(p, '=')), ri_carries.go(rest))

def ri_carries(s: String) -> Bool:
  ri_carries.go(String.split(s, '&'))

def ri_bare(+h: String, +f: String) -> Ri.Answer:
  ri_bare.at(ri_carries(h), ri_carries(f), String.is_empty(h), h, f)

def ri_described(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      SNil{}
    case Some{d}:
      String.concat([" (", d, ")"])

def ri_dots.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ri_dots_orig(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ri_dots.at(Char.is_eq(c, '.'), c, t, ri_dots_orig(t))

def ri_fragment(m: Maybe<&2, Ri.Cut>) -> String:
  match m:
    case None{}:
      SNil{}
    case Some{x}:
      match x:
        case Ri.Cut{h, u}:
          u

def ri_trim_start.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ri_trim_start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ri_trim_start.at(ri_space(c), c, t, ri_trim_start(t))

def ri_reason(s: String) -> String:
  String.reverse(ri_dots_orig(ri_trim_start(String.reverse(ri_trim_start(s)))))

def ri_notice(s: String) -> String:
  String.concat(["Login did not complete: ", ri_reason(s), ". Paste the address again, or open the login link again and sign in."])

def ri_parse.query(m: Maybe<&2, Ri.Cut>, rest: String) -> Ri.Answer:
  match m:
    case None{}:
      ri_from_params([ri_unslash(rest), SNil{}])
    case Some{x}:
      match x:
        case Ri.Cut{q, f}:
          ri_from_params([ri_unslash(q), f])

def ri_parse.hash(m: Maybe<&2, Ri.Cut>, v: String) -> Ri.Answer:
  match m:
    case None{}:
      ri_bare(v, SNil{})
    case Some{x}:
      match x:
        case Ri.Cut{h, f}:
          ri_bare(h, f)

def ri_parse.scheme(m: Maybe<&2, String>, +v: String) -> Ri.Answer:
  match m:
    case Some{rest}:
      ri_from_params([ri_fragment(ri_split(rest, '#'))])
    case None{}:
      ri_parse.hash(ri_split(v, '#'), v)

def ri_scheme.at(b: Bool, t: String, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match b:
    case True{}:
      Some{String.drop(t, 2n)}
    case False{}:
      r

def ri_scheme(s: String) -> Maybe<&2, String>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      ri_scheme.at(String.starts_with(SCon{c, t}, "://"), t, ri_scheme(t))

def ri_parse.at(m: Maybe<&2, Ri.Cut>, +v: String) -> Ri.Answer:
  match m:
    case Some{x}:
      match x:
        case Ri.Cut{h, +rest}:
          ri_parse.query(ri_split(rest, '#'), rest)
    case None{}:
      ri_parse.scheme(ri_scheme(v), v)

def ri_parse(s: String) -> Ri.Answer:
  +v = ri_clean(s)
  ri_parse.at(ri_split(v, '?'), v)

def ri_text(f: Ri.Fail) -> String:
  match f:
    case Ri.FMissing{}:
      "That address has no authorization code. Paste the full address of the page your browser ended on."
    case Ri.FMismatch{}:
      "That address is from a different login attempt (state mismatch). Paste the address from the browser tab this login opened."
    case Ri.FProvider{e, d}:
      String.concat(["The sign-in page reported an error: ", e, ri_described(d), ". Open the login link again and sign in, then paste the new address."])

def ri_verify.at(same: Bool, code: String, s: String) -> Ri.Answer:
  match same:
    case True{}:
      Ri.Pasted{code, Some{s}}
    case False{}:
      Ri.Failed{Ri.FMismatch{}}

def ri_verify(code: String, m: Maybe<&2, String>, +expected: String) -> Ri.Answer:
  match m:
    case None{}:
      Ri.Pasted{code, Some{expected}}
    case Some{+s}:
      ri_verify.at(String.eq(s, expected), code, s)

law redirect_input_parse_spec:
  for +s: String
  {Ri.parse(s) == ri_parse(s) : Ri.Answer}

law redirect_input_text_spec:
  for +f: Ri.Fail
  {Ri.text(f) == ri_text(f) : String}
