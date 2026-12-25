import Base
import ../bend/text_pat.bend as Tp
import ./base.bend as LawsBase

type SpRow is Data:
  SpOne{c: U32}
  SpRun{lo: U32, hi: U32}

def sp_row_has(+x: U32, w: SpRow) -> Bool:
  match w:
    case SpOne{c}:
      U32.is_eq(x, c)
    case SpRun{lo, hi}:
      Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def sp_rows_has.at(t: List<&2, SpRow>, w: SpRow, +x: U32) -> Bool:
  match t:
    case Nil{}:
      sp_row_has(x, w)
    case v <> u:
      Bool.or(sp_row_has(x, w), sp_rows_has.at(u, v, x))

def sp_rows_has(+x: U32, ws: List<&2, SpRow>) -> Bool:
  match ws:
    case Nil{}:
      False{}
    case w <> t:
      sp_rows_has.at(t, w, x)

def sp_white_space() -> List<&2, SpRow>:
  [SpRun{9, 13}, SpOne{32}, SpOne{133}, SpOne{160}, SpOne{5760}, SpRun{8192, 8202}, SpOne{8232}, SpOne{8233}, SpOne{8239}, SpOne{8287}, SpOne{12288}]

def sp_digits() -> List<&2, SpRow>:
  [SpRun{48, 57}]

def sp_digits_comma() -> List<&2, SpRow>:
  [SpRun{48, 57}, SpOne{44}]

def sp_line_feed() -> List<&2, SpRow>:
  [SpOne{10}]

def sp_cls(k: Tp.Cls, x: Char) -> Bool:
  match k:
    case Tp.CLit{c}:
      U32.is_eq(Char.to_u32(c), Char.to_u32(x))
    case Tp.CAny{}:
      Bool.not(sp_rows_has(Char.to_u32(x), sp_line_feed()))
    case Tp.CDig{}:
      sp_rows_has(Char.to_u32(x), sp_digits())
    case Tp.CDigC{}:
      sp_rows_has(Char.to_u32(x), sp_digits_comma())
    case Tp.CSp{}:
      sp_rows_has(Char.to_u32(x), sp_white_space())

def sp_lang(u: String, its: List<&2, Tp.It>) -> Bool:
  match u:
    case SNil{}:
      match its:
        case Nil{}:
          True{}
        case i <> k:
          match i:
            case Tp.One{c}:
              False{}
            case Tp.Star{c}:
              sp_lang(SNil{}, k)
    case SCon{+x, +t}:
      match its:
        case Nil{}:
          False{}
        case i <> +k:
          match i:
            case Tp.One{c}:
              Bool.and(sp_cls(c, x), sp_lang(t, k))
            case Tp.Star{+c}:
              Bool.or(sp_lang(SCon{x, t}, k), Bool.and(sp_cls(c, x), sp_lang(t, Tp.Star{c} <> k)))

type SpCase is Data:
  SpCaseRun{lo: U32, hi: U32, by: U32}
  SpCaseOne{c: U32, to: String}

def sp_case_folding() -> List<&2, SpCase>:
  [SpCaseRun{65, 90, 32}, SpCaseOne{383, "s"}, SpCaseOne{8490, "k"}]

def sp_lowercase() -> List<&2, SpCase>:
  [SpCaseRun{65, 90, 32}, SpCaseOne{304, SCon{'i', SCon{Chr{775}, SNil{}}}}, SpCaseOne{8490, "k"}]

def sp_case.pick(b: Bool, yes: String, no: String) -> String:
  match b:
    case True{}:
      yes
    case False{}:
      no

def sp_case(rows: List<&2, SpCase>, +x: U32) -> String:
  match rows:
    case Nil{}:
      SCon{Chr{x}, SNil{}}
    case r <> t:
      match r:
        case SpCaseRun{lo, hi, by}:
          sp_case.pick(Bool.and(U32.is_le(lo, x), U32.is_le(x, hi)), SCon{Chr{U32.add(x, by)}, SNil{}}, sp_case(t, x))
        case SpCaseOne{c, to}:
          sp_case.pick(U32.is_eq(x, c), to, sp_case(t, x))

def sp_case_str(+rows: List<&2, SpCase>, s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      String.append(sp_case(rows, Char.to_u32(c)), sp_case_str(rows, t))

def sp_fold(s: String) -> String:
  sp_case_str(sp_case_folding(), s)

def sp_lower(s: String) -> String:
  sp_case_str(sp_lowercase(), s)

def SpFound(a: Bool, s: String, its: List<&2, Tp.It>) -> Type:
  match a:
    case True{}:
      Sigma<&1, &1, String, u => Sigma<&1, &1, String, r => {s == String.append(u, r) : String} & {sp_lang(u, its) == True{} : Bool}>>
    case False{}:
      Sigma<&1, &1, String, x => Sigma<&1, &1, String, u => Sigma<&1, &1, String, r => {s == String.append(x, String.append(u, r)) : String} & {sp_lang(u, its) == True{} : Bool}>>>

def sp_found(anchored: Bool, +s: String, its: List<&2, Tp.It>) -> Bool:
  match anchored:
    case True{}:
      Tp.pm(s, its)
    case False{}:
      Tp.occ(s, its)

def sp_alts(+anchored: Bool, +s: String, alts: List<&2, List<&2, Tp.It>>) -> Bool:
  match alts:
    case Nil{}:
      False{}
    case its <> more:
      Bool.or(sp_found(anchored, s, its), sp_alts(anchored, s, more))

def sp_any(+s: String, ps: List<&2, Tp.Pat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      match p:
        case Tp.Pat{a, alts}:
          Bool.or(sp_alts(a, s, alts), sp_any(s, more))

law text_pat_class_table:
  for k: Tp.Cls
  for +x: Char
  {Tp.is1(k, x) == sp_cls(k, x) : Bool}

law text_pat_class_lit_self:
  for +c: Char
  {Tp.is1(Tp.CLit{c}, c) == True{} : Bool}

law text_pat_class_lit:
  for +c: Char
  for +x: Char
  for h: {Tp.is1(Tp.CLit{c}, x) == True{} : Bool}
  {x == c : Char}

law text_pat_prefix_complete:
  for +u: String
  for +its: List<&2, Tp.It>
  for +rest: String
  for h: {sp_lang(u, its) == True{} : Bool}
  {Tp.pm(String.append(u, rest), its) == True{} : Bool}

law text_pat_prefix_sound:
  for +s: String
  for +its: List<&2, Tp.It>
  for h: {Tp.pm(s, its) == True{} : Bool}
  exs u: String
  exs rest: String
  {s == String.append(u, rest) : String} & {sp_lang(u, its) == True{} : Bool}

law text_pat_search_complete:
  for +a: String
  for +u: String
  for +b: String
  for +its: List<&2, Tp.It>
  for h: {sp_lang(u, its) == True{} : Bool}
  {Tp.occ(String.append(a, String.append(u, b)), its) == True{} : Bool}

law text_pat_search_sound:
  for +s: String
  for +its: List<&2, Tp.It>
  for h: {Tp.occ(s, its) == True{} : Bool}
  exs a: String
  exs u: String
  exs b: String
  {s == String.append(a, String.append(u, b)) : String} & {sp_lang(u, its) == True{} : Bool}

law text_pat_hit_sound:
  for +s: String
  for +a: Bool
  for +alts: List<&2, List<&2, Tp.It>>
  for h: {Tp.hit(s, Tp.Pat{a, alts}) == True{} : Bool}
  exs pre: List<&2, List<&2, Tp.It>>
  exs its: List<&2, Tp.It>
  exs post: List<&2, List<&2, Tp.It>>
  {alts == List.append(&2, List<&2, Tp.It>, pre, its <> post) : List<&2, List<&2, Tp.It>>} & SpFound(a, s, its)

law text_pat_hit_complete:
  for +s: String
  for +a: Bool
  for +pre: List<&2, List<&2, Tp.It>>
  for +its: List<&2, Tp.It>
  for +post: List<&2, List<&2, Tp.It>>
  for h: SpFound(a, s, its)
  {Tp.hit(s, Tp.Pat{a, List.append(&2, List<&2, Tp.It>, pre, its <> post)}) == True{} : Bool}

law text_pat_any_sound:
  for +s: String
  for +ps: List<&2, Tp.Pat>
  for h: {Tp.any(s, ps) == True{} : Bool}
  exs pre: List<&2, Tp.Pat>
  exs a: Bool
  exs apre: List<&2, List<&2, Tp.It>>
  exs its: List<&2, Tp.It>
  exs apost: List<&2, List<&2, Tp.It>>
  exs post: List<&2, Tp.Pat>
  {ps == List.append(&2, Tp.Pat, pre, Tp.Pat{a, List.append(&2, List<&2, Tp.It>, apre, its <> apost)} <> post) : List<&2, Tp.Pat>} & SpFound(a, s, its)

law text_pat_any_complete:
  for +s: String
  for +pre: List<&2, Tp.Pat>
  for +a: Bool
  for +apre: List<&2, List<&2, Tp.It>>
  for +its: List<&2, Tp.It>
  for +apost: List<&2, List<&2, Tp.It>>
  for +post: List<&2, Tp.Pat>
  for h: SpFound(a, s, its)
  {Tp.any(s, List.append(&2, Tp.Pat, pre, Tp.Pat{a, List.append(&2, List<&2, Tp.It>, apre, its <> apost)} <> post)) == True{} : Bool}

law text_pat_any:
  for +s: String
  for +ps: List<&2, Tp.Pat>
  {Tp.any(s, ps) == sp_any(s, ps) : Bool}

law text_pat_hit:
  for +s: String
  for +p: Tp.Pat
  {Tp.hit(s, p) == sp_any(s, [p]) : Bool}

law text_pat_fold:
  for s: String
  {Tp.fold_str(s) == sp_fold(s) : String}

law text_pat_lower:
  for s: String
  {Tp.lower(s) == sp_lower(s) : String}

law text_pat_example:
  {[Tp.occ("max 12 tokens", [Tp.One{Tp.CDig{}}, Tp.Star{Tp.CDig{}}, Tp.One{Tp.CLit{' '}}, Tp.One{Tp.CLit{'t'}}]), Tp.occ(SCon{'a', SCon{'b', SCon{'\n', "c"}}}, [Tp.One{Tp.CLit{'a'}}, Tp.Star{Tp.CAny{}}, Tp.One{Tp.CLit{'c'}}]), Tp.pm(SCon{'4', SCon{Chr{8195}, "("}}, [Tp.One{Tp.CLit{'4'}}, Tp.Star{Tp.CSp{}}, Tp.One{Tp.CLit{'('}}]), Tp.occ(Tp.fold_str(SCon{'T', SCon{Chr{8490}, "N"}}), [Tp.One{Tp.CLit{'t'}}, Tp.One{Tp.CLit{'k'}}, Tp.One{Tp.CLit{'n'}}]), Tp.occ(Tp.lower(SCon{Chr{304}, "D"}), [Tp.One{Tp.CLit{'i'}}, Tp.One{Tp.CLit{'d'}}])] == [True{}, False{}, True{}, True{}, False{}] : List<&2, Bool>}
