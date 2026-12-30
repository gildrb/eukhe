import Base
import ../bend/phrase.bend as P

def sp_code_in(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def sp_none(cs: List<&2, Char>, +x: U32) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> t:
      Bool.and(Bool.not(U32.is_eq(Char.to_u32(c), x)), sp_none(t, x))

def sp_cls(k: P.Cls, x: Char) -> Bool:
  match k:
    case P.CIn{lo, hi}:
      sp_code_in(Char.to_u32(x), lo, hi)
    case P.COut{cs}:
      sp_none(cs, Char.to_u32(x))

def sp_word(x: Char) -> Bool:
  +v = Char.to_u32(x)
  Bool.or(sp_code_in(v, 97, 122), Bool.or(sp_code_in(v, 65, 90), Bool.or(sp_code_in(v, 48, 57), U32.is_eq(v, 95))))

def sp_lang(u: String, its: List<&2, P.It>) -> Bool:
  match u:
    case SNil{}:
      match its:
        case Nil{}:
          True{}
        case i <> k:
          match i:
            case P.One{c}:
              False{}
            case P.Opt{c}:
              sp_lang(SNil{}, k)
            case P.Star{c}:
              sp_lang(SNil{}, k)
    case SCon{+x, +t}:
      match its:
        case Nil{}:
          False{}
        case i <> +k:
          match i:
            case P.One{c}:
              Bool.and(sp_cls(c, x), sp_lang(t, k))
            case P.Opt{c}:
              Bool.or(sp_lang(SCon{x, t}, k), Bool.and(sp_cls(c, x), sp_lang(t, k)))
            case P.Star{+c}:
              Bool.or(sp_lang(SCon{x, t}, k), Bool.and(sp_cls(c, x), sp_lang(t, P.Star{c} <> k)))

def sp_end_ok(e: P.Edge, b: String) -> Bool:
  match e:
    case P.EFree{}:
      True{}
    case P.EWord{}:
      match b:
        case SNil{}:
          True{}
        case SCon{x, t}:
          Bool.not(sp_word(x))
    case P.EText{}:
      String.is_empty(b)

def sp_last_free(a: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{x, t}:
      match t:
        case SNil{}:
          Bool.not(sp_word(x))
        case SCon{y, w}:
          sp_last_free(SCon{y, w})

def sp_start_ok(e: P.Edge, a: String) -> Bool:
  match e:
    case P.EFree{}:
      True{}
    case P.EWord{}:
      sp_last_free(a)
    case P.EText{}:
      String.is_empty(a)

def sp_any(+s: String, phs: List<&2, P.Ph>) -> Bool:
  match phs:
    case Nil{}:
      False{}
    case p <> more:
      Bool.or(P.found(s, p), sp_any(s, more))

def sp_x_word() -> P.Ph:
  P.Ph{P.EFree{}, [P.One{P.CIn{120, 120}}], P.EWord{}}

law phrase_class_example:
  {[P.found("x/", sp_x_word()), P.found("x0", sp_x_word()), P.found("x9", sp_x_word()), P.found("x:", sp_x_word()), P.found("x@", sp_x_word()), P.found("xA", sp_x_word()), P.found("xZ", sp_x_word()), P.found("x[", sp_x_word()), P.found("x`", sp_x_word()), P.found("xa", sp_x_word()), P.found("xz", sp_x_word()), P.found("x{", sp_x_word()), P.found("x_", sp_x_word()), P.found(SCon{'x', SCon{Chr{233}, ""}}, sp_x_word()), P.found(SCon{'x', SCon{Chr{1632}, ""}}, sp_x_word()), P.found("a", P.Ph{P.EFree{}, [P.One{P.CIn{98, 100}}], P.EFree{}}), P.found("b", P.Ph{P.EFree{}, [P.One{P.CIn{98, 100}}], P.EFree{}}), P.found("d", P.Ph{P.EFree{}, [P.One{P.CIn{98, 100}}], P.EFree{}}), P.found("e", P.Ph{P.EFree{}, [P.One{P.CIn{98, 100}}], P.EFree{}}), P.found("b", P.Ph{P.EFree{}, [P.One{P.COut{['b', 'c']}}], P.EFree{}}), P.found("c", P.Ph{P.EFree{}, [P.One{P.COut{['b', 'c']}}], P.EFree{}}), P.found("d", P.Ph{P.EFree{}, [P.One{P.COut{['b', 'c']}}], P.EFree{}})] == [True{}, False{}, False{}, True{}, True{}, False{}, False{}, True{}, True{}, False{}, False{}, True{}, False{}, True{}, True{}, False{}, True{}, True{}, False{}, False{}, False{}, True{}] : List<&2, Bool>}

law phrase_prefix_complete:
  for +u: String
  for +its: List<&2, P.It>
  for +rest: String
  for +end: P.Edge
  for h: {sp_lang(u, its) == True{} : Bool}
  for he: {sp_end_ok(end, rest) == True{} : Bool}
  {P.pm(String.append(u, rest), its, end) == True{} : Bool}

law phrase_prefix_sound:
  for +s: String
  for +its: List<&2, P.It>
  for +end: P.Edge
  for h: {P.pm(s, its, end) == True{} : Bool}
  exs u: String
  exs rest: String
  {s == String.append(u, rest) : String} & ({sp_lang(u, its) == True{} : Bool} & {sp_end_ok(end, rest) == True{} : Bool})

law phrase_search_complete:
  for +a: String
  for +u: String
  for +b: String
  for +st: P.Edge
  for +its: List<&2, P.It>
  for +en: P.Edge
  for h: {sp_lang(u, its) == True{} : Bool}
  for hs: {sp_start_ok(st, a) == True{} : Bool}
  for he: {sp_end_ok(en, b) == True{} : Bool}
  {P.found(String.append(a, String.append(u, b)), P.Ph{st, its, en}) == True{} : Bool}

law phrase_search_sound:
  for +s: String
  for +st: P.Edge
  for +its: List<&2, P.It>
  for +en: P.Edge
  for h: {P.found(s, P.Ph{st, its, en}) == True{} : Bool}
  exs a: String
  exs u: String
  exs b: String
  {s == String.append(a, String.append(u, b)) : String} & ({sp_lang(u, its) == True{} : Bool} & ({sp_start_ok(st, a) == True{} : Bool} & {sp_end_ok(en, b) == True{} : Bool}))

law phrase_any:
  for +s: String
  for +phs: List<&2, P.Ph>
  {P.any(s, phs) == sp_any(s, phs) : Bool}

law phrase_example:
  {[P.found("ab c", P.Ph{P.EWord{}, [P.One{P.CIn{97, 97}}, P.One{P.CIn{98, 98}}], P.EWord{}}), P.found("c ab", P.Ph{P.EWord{}, [P.One{P.CIn{97, 97}}, P.One{P.CIn{98, 98}}], P.EWord{}}), P.found("ab_", P.Ph{P.EWord{}, [P.One{P.CIn{97, 97}}, P.One{P.CIn{98, 98}}], P.EWord{}}), P.found("1429", P.Ph{P.EWord{}, [P.One{P.CIn{52, 52}}, P.One{P.CIn{50, 50}}], P.EFree{}}), P.found("a-b", P.Ph{P.EFree{}, [P.One{P.CIn{97, 97}}, P.Opt{P.COut{['\n']}}, P.One{P.CIn{98, 98}}], P.EFree{}}), P.found("ab", P.Ph{P.EFree{}, [P.One{P.CIn{97, 97}}, P.Opt{P.COut{['\n']}}, P.One{P.CIn{98, 98}}], P.EFree{}}), P.found(SCon{'a', SCon{'\n', "b"}}, P.Ph{P.EFree{}, [P.One{P.CIn{97, 97}}, P.Opt{P.COut{['\n']}}, P.One{P.CIn{98, 98}}], P.EFree{}}), P.found("ba", P.Ph{P.EText{}, [P.One{P.CIn{97, 97}}], P.EFree{}}), P.found("ab", P.Ph{P.EText{}, [P.One{P.CIn{97, 97}}], P.EFree{}}), P.found("ab", P.Ph{P.EFree{}, [P.One{P.CIn{97, 97}}], P.EText{}})] == [True{}, True{}, False{}, False{}, True{}, True{}, False{}, False{}, True{}, False{}] : List<&2, Bool>}
