import Base
import ../bend/dash_access.bend as Ac
import ../bend/ffi_dash_access.bend as FAc
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_forbidden(+c: Char) -> Bool:
  Bool.or(Char.is_eq(c, '@'), Bool.or(Char.is_eq(c, '/'), Bool.or(Char.is_eq(c, '?'), Bool.or(Char.is_eq(c, '#'), Char.is_eq(c, ' ')))))

def sp_holds(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(sp_forbidden(c), sp_holds(t))

def sp_has(s: String, +k: Char) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(Char.is_eq(c, k), sp_has(t, k))

def sp_all_digits(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Char.is_digit(c), sp_all_digits(t))

def sp_value.go(s: String, +acc: Nat) -> Nat:
  match s:
    case SNil{}:
      acc
    case SCon{c, t}:
      sp_value.go(t, Nat.add(Nat.mul(10n, acc), U32.to_nat(U32.sub(Char.to_u32(c), 48))))

def sp_value(+acc: Nat, s: String) -> Nat:
  sp_value.go(s, acc)

type SpPort is Data:
  SpPort{plus: Bool, digits: String}

type SpAuth is Data:
  SpPlain{host: String, port: Maybe<&2, SpPort>}
  SpBracket{inside: String, port: Maybe<&2, SpPort>}

def sp_sign(plus: Bool, ds: String) -> String:
  match plus:
    case True{}:
      SCon{'+', ds}
    case False{}:
      ds

def sp_port_text(p: Maybe<&2, SpPort>) -> String:
  match p:
    case None{}:
      SNil{}
    case Some{q}:
      match q:
        case SpPort{plus, ds}:
          SCon{':', sp_sign(plus, ds)}

def sp_spell(a: SpAuth) -> String:
  match a:
    case SpPlain{h, p}:
      String.append(h, sp_port_text(p))
    case SpBracket{i, p}:
      SCon{'[', String.append(i, SCon{']', sp_port_text(p)})}

def sp_name(a: SpAuth) -> String:
  match a:
    case SpPlain{h, p}:
      h
    case SpBracket{i, p}:
      SCon{'[', String.append(i, "]")}

def sp_port_of(p: Maybe<&2, SpPort>) -> Maybe<&2, Nat>:
  match p:
    case None{}:
      None{}
    case Some{q}:
      match q:
        case SpPort{plus, ds}:
          Some{sp_value(0n, ds)}

def sp_port(a: SpAuth) -> Maybe<&2, Nat>:
  match a:
    case SpPlain{h, p}:
      sp_port_of(p)
    case SpBracket{i, p}:
      sp_port_of(p)

def sp_port_ok(p: Maybe<&2, SpPort>) -> Bool:
  match p:
    case None{}:
      True{}
    case Some{q}:
      match q:
        case SpPort{plus, +ds}:
          Bool.and(Bool.not(String.is_empty(ds)), Bool.and(sp_all_digits(ds), Nat.is_le(sp_value(0n, ds), 65535n)))

def sp_plain_ok(h: String) -> Bool:
  match h:
    case SNil{}:
      False{}
    case SCon{+c, t}:
      Bool.and(Bool.not(Char.is_eq(c, '[')), Bool.not(sp_has(SCon{c, t}, ':')))

def sp_well.parts(a: SpAuth) -> Bool:
  match a:
    case SpPlain{h, p}:
      Bool.and(sp_plain_ok(h), sp_port_ok(p))
    case SpBracket{i, p}:
      Bool.and(Bool.not(sp_has(i, ']')), sp_port_ok(p))

def sp_well(+a: SpAuth) -> Bool:
  Bool.and(Bool.not(sp_holds(sp_spell(a))), sp_well.parts(a))

def sp_lower(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      SCon{Char.to_lower(c), sp_lower(t)}

def sp_ci(a: String, b: String) -> Bool:
  LawsBase.text_same(sp_lower(a), sp_lower(b))

def sp_any_ci(+n: String, xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(sp_ci(x, n), sp_any_ci(n, t))

def sp_named(+n: String, al: List<&2, String>) -> Bool:
  sp_any_ci(n, "127.0.0.1" <> "localhost" <> "[::1]" <> al)

type SpScheme is Data:
  SpScheme{name: String, port: Nat}

def sp_schemes() -> List<&2, SpScheme>:
  [SpScheme{"http", 80n}, SpScheme{"https", 443n}]

def sp_scheme.at(b: Bool, d: Nat, r: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{d}
    case False{}:
      r

def sp_scheme.in(+sc: String, ts: List<&2, SpScheme>) -> Maybe<&2, Nat>:
  match ts:
    case Nil{}:
      None{}
    case t <> rest:
      match t:
        case SpScheme{w, d}:
          sp_scheme.at(sp_ci(sc, w), d, sp_scheme.in(sc, rest))

def sp_scheme(+sc: String) -> Maybe<&2, Nat>:
  sp_scheme.in(sc, sp_schemes())

def sp_origin_text(sc: String, a: SpAuth) -> String:
  String.append(sc, SCon{':', SCon{'/', SCon{'/', sp_spell(a)}}})

def sp_port_or(m: Maybe<&2, Nat>, d: Nat) -> Nat:
  match m:
    case None{}:
      d
    case Some{n}:
      n

def sp_same_site(+d: Nat, +a: SpAuth, +b: SpAuth) -> Bool:
  Bool.and(sp_ci(sp_name(a), sp_name(b)), Nat.is_eq(sp_port_or(sp_port(a), d), sp_port_or(sp_port(b), d)))

type SpOrigin is Data:
  SpOrigin{scheme: String, page: SpAuth, host: SpAuth}

def sp_o_origin(w: SpOrigin) -> String:
  match w:
    case SpOrigin{sc, a, b}:
      sp_origin_text(sc, a)

def sp_o_host(w: SpOrigin) -> String:
  match w:
    case SpOrigin{sc, a, b}:
      sp_spell(b)

def sp_o_ok(w: SpOrigin) -> Bool:
  match w:
    case SpOrigin{+sc, +a, +b}:
      Bool.and(Maybe.is_some(&2, Nat, sp_scheme(sc)), Bool.and(sp_well(a), sp_well(b)))

def sp_w_req(q: FAc.Req, rest: String) -> String:
  match q:
    case FAc.QHost{h, al}:
      Wr.put_nat(0n, Wr.put_str(h, Wr.put_list(~String, ~Wr.put_str, al, rest)))
    case FAc.QOrigin{o, h}:
      Wr.put_nat(1n, Wr.put_str(o, Wr.put_str(h, rest)))

def sp_w_reply(q: FAc.Req) -> String:
  match q:
    case FAc.QHost{h, al}:
      Wr.put_bool(Ac.host_allowed(h, al), "")
    case FAc.QOrigin{o, h}:
      Wr.put_bool(Ac.same_origin(o, h), "")

def sp_fit_strs(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(LawsBase.wire_fits(String.length(x)), sp_fit_strs(t))

def sp_fit_req(q: FAc.Req) -> Bool:
  match q:
    case FAc.QHost{h, +al}:
      Bool.and(LawsBase.wire_fits(String.length(h)), Bool.and(LawsBase.wire_fits(List.length(&2, String, al)), sp_fit_strs(al)))
    case FAc.QOrigin{o, h}:
      Bool.and(LawsBase.wire_fits(String.length(o)), LawsBase.wire_fits(String.length(h)))

type PortDigit is Data:
  P0{}
  P1{}
  P2{}
  P3{}
  P4{}
  P5{}
  P6{}
  P7{}
  P8{}
  P9{}

type PortLead is Data:
  L1{}
  L2{}
  L3{}
  L4{}
  L5{}
  L6{}
  L7{}
  L8{}
  L9{}

def sp_digit(d: PortDigit) -> Char:
  match d:
    case P0{}:
      '0'
    case P1{}:
      '1'
    case P2{}:
      '2'
    case P3{}:
      '3'
    case P4{}:
      '4'
    case P5{}:
      '5'
    case P6{}:
      '6'
    case P7{}:
      '7'
    case P8{}:
      '8'
    case P9{}:
      '9'

def sp_lead(d: PortLead) -> Char:
  match d:
    case L1{}:
      '1'
    case L2{}:
      '2'
    case L3{}:
      '3'
    case L4{}:
      '4'
    case L5{}:
      '5'
    case L6{}:
      '6'
    case L7{}:
      '7'
    case L8{}:
      '8'
    case L9{}:
      '9'

def sp_digits(ds: List<&2, PortDigit>) -> String:
  match ds:
    case Nil{}:
      SNil{}
    case d <> t:
      SCon{sp_digit(d), sp_digits(t)}

law dash_access_host_spelled:
  for +a: SpAuth
  for +al: List<&2, String>
  for ok: {sp_well(a) == True{} : Bool}
  {Ac.host_allowed(sp_spell(a), al) == sp_named(sp_name(a), al) : Bool}

law dash_access_host_only_spelled:
  for +h: String
  for +al: List<&2, String>
  for yes: {Ac.host_allowed(h, al) == True{} : Bool}
  exs a: SpAuth
  {h == sp_spell(a) : String} & {sp_well(a) == True{} : Bool}

law dash_access_origin_spelled:
  for +sc: String
  for +d: Nat
  for +a: SpAuth
  for +b: SpAuth
  for scheme: {sp_scheme(sc) == Some{d} : Maybe<&2, Nat>}
  for wa: {sp_well(a) == True{} : Bool}
  for wb: {sp_well(b) == True{} : Bool}
  {Ac.same_origin(sp_origin_text(sc, a), sp_spell(b)) == sp_same_site(d, a, b) : Bool}

law dash_access_origin_only_spelled:
  for +o: String
  for +h: String
  for yes: {Ac.same_origin(o, h) == True{} : Bool}
  exs w: SpOrigin
  {o == sp_o_origin(w) : String} & {h == sp_o_host(w) : String} & {sp_o_ok(w) == True{} : Bool}

law dash_access_host_long_port:
  for +n: String
  for +a: PortLead
  for +d1: PortDigit
  for +d2: PortDigit
  for +d3: PortDigit
  for +d4: PortDigit
  for +d5: PortDigit
  for +ds: List<&2, PortDigit>
  for +al: List<&2, String>
  {Ac.host_allowed(String.append(n, SCon{':', SCon{sp_lead(a), sp_digits(d1 <> d2 <> d3 <> d4 <> d5 <> ds)}}), al) == False{} : Bool}

law dash_access_host_01_example:
  {Ac.host_allowed("127.0.0.1:8377", ["box.tail1234.ts.net"]) == True{} : Bool}

law dash_access_host_02_example:
  {Ac.host_allowed("127.0.0.1", []) == True{} : Bool}

law dash_access_host_03_example:
  {Ac.host_allowed("LOCALHOST:1", []) == True{} : Bool}

law dash_access_host_04_example:
  {Ac.host_allowed("[::1]:8377", []) == True{} : Bool}

law dash_access_host_05_example:
  {Ac.host_allowed("[::1]", []) == True{} : Bool}

law dash_access_host_06_example:
  {Ac.host_allowed("box.tail1234.ts.net", ["box.tail1234.ts.net"]) == True{} : Bool}

law dash_access_host_07_example:
  {Ac.host_allowed("Box.Tail1234.ts.net:443", ["box.tail1234.ts.net"]) == True{} : Bool}

law dash_access_host_08_example:
  {Ac.host_allowed("evil.example:8377", ["box.tail1234.ts.net"]) == False{} : Bool}

law dash_access_host_09_example:
  {Ac.host_allowed("127.0.0.1.evil.example", []) == False{} : Bool}

law dash_access_host_10_example:
  {Ac.host_allowed("localhost.", []) == False{} : Bool}

law dash_access_host_11_example:
  {Ac.host_allowed("", []) == False{} : Bool}

law dash_access_host_12_example:
  {Ac.host_allowed("127.0.0.1:http", []) == False{} : Bool}

law dash_access_host_13_example:
  {Ac.host_allowed("user@127.0.0.1", []) == False{} : Bool}

law dash_access_host_14_example:
  {Ac.host_allowed("::1", []) == False{} : Bool}

law dash_access_host_15_example:
  {Ac.host_allowed("localhost:65535", []) == True{} : Bool}

law dash_access_host_16_example:
  {Ac.host_allowed("localhost:65536", []) == False{} : Bool}

law dash_access_host_17_example:
  {Ac.host_allowed("localhost:000080", []) == True{} : Bool}

law dash_access_host_18_example:
  {Ac.host_allowed("localhost:+80", []) == True{} : Bool}

law dash_access_host_19_example:
  {Ac.host_allowed("localhost:+", []) == False{} : Bool}

law dash_access_host_20_example:
  {Ac.host_allowed("localhost:", []) == False{} : Bool}

law dash_access_host_21_example:
  {Ac.host_allowed("localhost:-1", []) == False{} : Bool}

law dash_access_host_22_example:
  {Ac.host_allowed("localhost:100000", []) == False{} : Bool}

law dash_access_host_23_example:
  {Ac.host_allowed("[::1]]:80", []) == False{} : Bool}

law dash_access_host_24_example:
  {Ac.host_allowed("[::1]x", []) == False{} : Bool}

law dash_access_host_25_example:
  {Ac.host_allowed("a:b:80", ["a:b"]) == False{} : Bool}

law dash_access_origin_example:
  {[Ac.same_origin("http://127.0.0.1:8377", "127.0.0.1:8377"), Ac.same_origin("https://box.ts.net", "box.ts.net"), Ac.same_origin("https://box.ts.net", "box.ts.net:443"), Ac.same_origin("http://localhost", "localhost:80"), Ac.same_origin("http://[::1]:9", "[::1]:9"), Ac.same_origin("http://127.0.0.1:8377", "localhost:8377"), Ac.same_origin("http://127.0.0.1:9999", "127.0.0.1:8377"), Ac.same_origin("https://evil.example", "127.0.0.1:8377"), Ac.same_origin("http://box.ts.net", "box.ts.net:443"), Ac.same_origin("null", "127.0.0.1:8377"), Ac.same_origin("file://", "127.0.0.1:8377"), Ac.same_origin("http://127.0.0.1:8377/path", "127.0.0.1:8377"), Ac.same_origin("HTTP://Box.ts.net", "box.TS.net:80")] == [True{}, True{}, True{}, True{}, True{}, False{}, False{}, False{}, False{}, False{}, False{}, False{}, True{}] : List<&2, Bool>}

law dash_access_entry_answers:
  for +q: FAc.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FAc.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law dash_access_entry_reads:
  for +q: FAc.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FAc.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FAc.Req>}

law dash_access_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FAc.ffi(s)) == False{} : Bool}
  exs r: FAc.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law dash_access_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FAc.ffi(s)) == True{} : Bool}
  {FAc.ffi(s) == Wr.err("dash_access: malformed request") : String}

law dash_access_entry_example:
  {[FAc.ffi("0,14,localhost:83770,"), FAc.ffi("0,6,box:801,3,box"), FAc.ffi("0,6,evil:10,"), FAc.ffi("1,16,http://localhost9,localhost"), FAc.ffi("1,4,null9,localhost"), FAc.ffi("2,"), FAc.ffi("0,6,evil:10,x")] == ["T", "T", "F", "T", "F", Wr.err("dash_access: malformed request"), Wr.err("dash_access: malformed request")] : List<&2, String>}
