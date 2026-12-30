import Base
import ../../bend/arg_repair.bend as Ar
import ../../spec/harness/arguments.bend as ArgSpec

type Cp is Data:
  CpOne{x: U32}
  CpSpan{lo: U32, hi: U32}

def sp_white_cps() -> List<&2, Cp>:
  [CpSpan{9, 13}, CpOne{32}, CpOne{133}, CpOne{160}, CpOne{5760}, CpSpan{8192, 8202}, CpOne{8232}, CpOne{8233}, CpOne{8239}, CpOne{8287}, CpOne{12288}]

def sp_in_cp(+x: U32, c: Cp) -> Bool:
  match c:
    case CpOne{y}:
      U32.is_eq(x, y)
    case CpSpan{lo, hi}:
      Bool.and(U32.is_ge(x, lo), U32.is_le(x, hi))

def sp_in_cps(+x: U32, cs: List<&2, Cp>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> t:
      Bool.or(sp_in_cp(x, c), sp_in_cps(x, t))

def sp_white(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      sp_in_cps(x, sp_white_cps())

def sp_all_white(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sp_white(c), sp_all_white(t))

def sp_ends_white(t: String, c: Char) -> Bool:
  match t:
    case SNil{}:
      sp_white(c)
    case SCon{d, u}:
      sp_ends_white(u, d)

def sp_bare(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+c, +u}:
      Bool.and(Bool.not(sp_white(c)), Bool.not(sp_ends_white(u, c)))

def sp_bare_m(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{u}:
      sp_bare(u)

def sp_lower.at(up: Bool, x: U32) -> U32:
  match up:
    case True{}:
      U32.add(x, 32)
    case False{}:
      x

def sp_lower(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          SCon{Chr{sp_lower.at(Bool.and(U32.is_ge(x, 65), U32.is_le(x, 90)), x)}, sp_lower(t)}

def sp_bool.of(yes: Bool, no: Bool) -> Maybe<&2, Ar.To>:
  match yes:
    case True{}:
      Some{Ar.TBool{True{}}}
    case False{}:
      match no:
        case True{}:
          Some{Ar.TBool{False{}}}
        case False{}:
          None{}

def sp_bool.word(+w: String) -> Maybe<&2, Ar.To>:
  sp_bool.of(ArgSpec.member(w, ["true", "1", "yes", "on"]), ArgSpec.member(w, ["false", "0", "no", "off"]))

def sp_bool(m: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match m:
    case None{}:
      None{}
    case Some{u}:
      sp_bool.word(sp_lower(u))

type Dig is Data:
  D0{}
  D1{}
  D2{}
  D3{}
  D4{}
  D5{}
  D6{}
  D7{}
  D8{}
  D9{}

def sp_dig(d: Dig) -> Char:
  match d:
    case D0{}:
      '0'
    case D1{}:
      '1'
    case D2{}:
      '2'
    case D3{}:
      '3'
    case D4{}:
      '4'
    case D5{}:
      '5'
    case D6{}:
      '6'
    case D7{}:
      '7'
    case D8{}:
      '8'
    case D9{}:
      '9'

def sp_zero(d: Dig) -> Bool:
  match d:
    case D0{}:
      True{}
    case D1{}:
      False{}
    case D2{}:
      False{}
    case D3{}:
      False{}
    case D4{}:
      False{}
    case D5{}:
      False{}
    case D6{}:
      False{}
    case D7{}:
      False{}
    case D8{}:
      False{}
    case D9{}:
      False{}

def sp_digs(ds: List<&2, Dig>) -> String:
  match ds:
    case Nil{}:
      SNil{}
    case d <> t:
      SCon{sp_dig(d), sp_digs(t)}

def sp_zeros(n: Nat) -> String:
  match n:
    case 0n:
      SNil{}
    case 1n+p:
      SCon{'0', sp_zeros(p)}

type Sign is Data:
  SgNone{}
  SgPlus{}
  SgMinus{}

def sp_sign(s: Sign) -> String:
  match s:
    case SgNone{}:
      ""
    case SgPlus{}:
      "+"
    case SgMinus{}:
      "-"

def sp_fits(s: Sign, +d: String) -> Bool:
  match s:
    case SgMinus{}:
      Bool.or(Nat.is_lt(String.length(d), 19n), Bool.and(Nat.is_eq(String.length(d), 19n), String.is_le(d, "9223372036854775808")))
    case SgNone{}:
      Bool.or(Nat.is_lt(String.length(d), 19n), Bool.and(Nat.is_eq(String.length(d), 19n), String.is_le(d, "9223372036854775807")))
    case SgPlus{}:
      Bool.or(Nat.is_lt(String.length(d), 19n), Bool.and(Nat.is_eq(String.length(d), 19n), String.is_le(d, "9223372036854775807")))

def sp_when(b: Bool, t: Ar.To) -> Maybe<&2, Ar.To>:
  match b:
    case True{}:
      Some{t}
    case False{}:
      None{}

def sp_int(+s: Sign, +d: String) -> Maybe<&2, Ar.To>:
  match s:
    case SgMinus{}:
      sp_when(sp_fits(SgMinus{}, d), Ar.TNum{String.append("-", d)})
    case SgNone{}:
      sp_when(sp_fits(SgNone{}, d), Ar.TNum{d})
    case SgPlus{}:
      sp_when(sp_fits(SgPlus{}, d), Ar.TNum{d})

def sp_digit(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.and(U32.is_ge(x, 48), U32.is_le(x, 57))

def sp_all_digits(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sp_digit(c), sp_all_digits(t))

def sp_some_digits(+s: String) -> Bool:
  Bool.and(Bool.not(String.is_empty(s)), sp_all_digits(s))

def sp_int_text.at(minus: Bool, plus: Bool, c: Char, t: String) -> Bool:
  match minus:
    case True{}:
      sp_some_digits(t)
    case False{}:
      match plus:
        case True{}:
          sp_some_digits(t)
        case False{}:
          sp_some_digits(SCon{c, t})

def sp_int_text(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, t}:
      sp_int_text.at(Char.is_eq(c, '-'), Char.is_eq(c, '+'), c, t)

def sp_int_m(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{u}:
      sp_int_text(u)

def sp_json_bool(b: Bool) -> String:
  match b:
    case True{}:
      "true"
    case False{}:
      "false"

def sp_as_string(v: Ar.Val) -> Maybe<&2, Ar.To>:
  match v:
    case Ar.VBool{b}:
      Some{Ar.TStr{sp_json_bool(b)}}
    case Ar.VNum{x}:
      Some{Ar.TStr{x}}
    case Ar.VNull{}:
      None{}
    case Ar.VStr{t, n, sh}:
      None{}
    case Ar.VArr{}:
      None{}
    case Ar.VObj{}:
      None{}

def sp_as_number(v: Ar.Val) -> Maybe<&2, Ar.To>:
  match v:
    case Ar.VStr{t, n, sh}:
      match n:
        case Some{x}:
          Some{Ar.TNum{x}}
        case None{}:
          None{}
    case Ar.VNull{}:
      None{}
    case Ar.VBool{b}:
      None{}
    case Ar.VNum{x}:
      None{}
    case Ar.VArr{}:
      None{}
    case Ar.VObj{}:
      None{}

def sp_shape_obj(sh: Ar.Shape) -> Bool:
  match sh:
    case Ar.SBrace{o}:
      o
    case Ar.SPlain{}:
      False{}
    case Ar.SBracket{a}:
      False{}

def sp_as_object(v: Ar.Val) -> Maybe<&2, Ar.To>:
  match v:
    case Ar.VStr{t, n, sh}:
      sp_when(sp_shape_obj(sh), Ar.TObj{})
    case Ar.VNull{}:
      None{}
    case Ar.VBool{b}:
      None{}
    case Ar.VNum{x}:
      None{}
    case Ar.VArr{}:
      None{}
    case Ar.VObj{}:
      None{}

def sp_lone(it: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match it:
    case Some{t}:
      sp_when(String.eq(t, "string"), Ar.TOne{})
    case None{}:
      None{}

def sp_as_array.str(it: Maybe<&2, String>, sh: Ar.Shape) -> Maybe<&2, Ar.To>:
  match sh:
    case Ar.SBracket{a}:
      sp_when(a, Ar.TArr{})
    case Ar.SPlain{}:
      sp_lone(it)
    case Ar.SBrace{o}:
      sp_lone(it)

def sp_as_array(it: Maybe<&2, String>, v: Ar.Val) -> Maybe<&2, Ar.To>:
  match v:
    case Ar.VStr{t, n, sh}:
      sp_as_array.str(it, sh)
    case Ar.VNull{}:
      None{}
    case Ar.VBool{b}:
      None{}
    case Ar.VNum{x}:
      None{}
    case Ar.VArr{}:
      None{}
    case Ar.VObj{}:
      None{}

law arg_repair_coerce_trims:
  for +p: Maybe<&2, Ar.Prop>
  for +a: String
  for +u: String
  for +b: String
  for +n: Maybe<&2, String>
  for +sh: Ar.Shape
  for ha: {sp_all_white(a) == True{} : Bool}
  for hb: {sp_all_white(b) == True{} : Bool}
  for hu: {sp_bare(u) == True{} : Bool}
  {Ar.coerce(p, Ar.VStr{Some{String.append(a, String.append(u, b))}, n, sh}) == Ar.coerce(p, Ar.VStr{Some{u}, n, sh}) : Maybe<&2, Ar.To>}

law arg_repair_coerce_bool:
  for +n: String
  for +it: Maybe<&2, String>
  for +m: Maybe<&2, String>
  for +num: Maybe<&2, String>
  for +sh: Ar.Shape
  for hm: {sp_bare_m(m) == True{} : Bool}
  {Ar.coerce(Some{Ar.Prop{n, Some{"boolean"}, it}}, Ar.VStr{m, num, sh}) == sp_bool(m) : Maybe<&2, Ar.To>}

law arg_repair_coerce_int:
  for +n: String
  for +it: Maybe<&2, String>
  for +num: Maybe<&2, String>
  for +sh: Ar.Shape
  for +s: Sign
  for +z: Nat
  for +d: Dig
  for +ds: List<&2, Dig>
  for nz: {sp_zero(d) == False{} : Bool}
  {Ar.coerce(Some{Ar.Prop{n, Some{"integer"}, it}}, Ar.VStr{Some{String.append(sp_sign(s), String.append(sp_zeros(z), sp_digs(d <> ds)))}, num, sh}) == sp_int(s, sp_digs(d <> ds)) : Maybe<&2, Ar.To>}

law arg_repair_coerce_int_zero:
  for +n: String
  for +it: Maybe<&2, String>
  for +num: Maybe<&2, String>
  for +sh: Ar.Shape
  for +s: Sign
  for +z: Nat
  {Ar.coerce(Some{Ar.Prop{n, Some{"integer"}, it}}, Ar.VStr{Some{String.append(sp_sign(s), sp_zeros(1n+z))}, num, sh}) == Some{Ar.TNum{"0"}} : Maybe<&2, Ar.To>}

law arg_repair_coerce_int_text:
  for +n: String
  for +it: Maybe<&2, String>
  for +m: Maybe<&2, String>
  for +num: Maybe<&2, String>
  for +sh: Ar.Shape
  for hm: {sp_bare_m(m) == True{} : Bool}
  for hi: {sp_int_m(m) == False{} : Bool}
  {Ar.coerce(Some{Ar.Prop{n, Some{"integer"}, it}}, Ar.VStr{m, num, sh}) == None{} : Maybe<&2, Ar.To>}

law arg_repair_coerce_string:
  for +n: String
  for +it: Maybe<&2, String>
  for +v: Ar.Val
  {Ar.coerce(Some{Ar.Prop{n, Some{"string"}, it}}, v) == sp_as_string(v) : Maybe<&2, Ar.To>}

law arg_repair_coerce_number:
  for +n: String
  for +it: Maybe<&2, String>
  for +v: Ar.Val
  {Ar.coerce(Some{Ar.Prop{n, Some{"number"}, it}}, v) == sp_as_number(v) : Maybe<&2, Ar.To>}

law arg_repair_coerce_object:
  for +n: String
  for +it: Maybe<&2, String>
  for +v: Ar.Val
  {Ar.coerce(Some{Ar.Prop{n, Some{"object"}, it}}, v) == sp_as_object(v) : Maybe<&2, Ar.To>}

law arg_repair_coerce_array:
  for +n: String
  for +it: Maybe<&2, String>
  for +v: Ar.Val
  {Ar.coerce(Some{Ar.Prop{n, Some{"array"}, it}}, v) == sp_as_array(it, v) : Maybe<&2, Ar.To>}
