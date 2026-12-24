import Base
import ../bend/glob/parse.bend as GParse
import ../bend/glob/items.bend as GItems
import ../bend/glob/match.bend as GMatch
import ../bend/glob/queries.bend as GQuery

def sp_letter(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), Bool.and(U32.is_le(97, x), U32.is_le(x, 122)))

type SpCase is Data:
  SpCase{u: U32, l: U32}

type SpTwo is Data:
  SpTwo{a: Bool, b: Bool}

def sp_case_pairs() -> List<&2, SpCase>:
  [SpCase{65, 97}, SpCase{66, 98}, SpCase{67, 99}, SpCase{68, 100}, SpCase{69, 101}, SpCase{70, 102}, SpCase{71, 103}, SpCase{72, 104}, SpCase{73, 105}, SpCase{74, 106}, SpCase{75, 107}, SpCase{76, 108}, SpCase{77, 109}, SpCase{78, 110}, SpCase{79, 111}, SpCase{80, 112}, SpCase{81, 113}, SpCase{82, 114}, SpCase{83, 115}, SpCase{84, 116}, SpCase{85, 117}, SpCase{86, 118}, SpCase{87, 119}, SpCase{88, 120}, SpCase{89, 121}, SpCase{90, 122}]

def sp_unfolded(+rs: List<&2, GItems.BR>, +x: U32) -> Bool:
  GMatch.bc(GItems.BSet{False{}, False{}, rs}, x)

def sp_folded(+rs: List<&2, GItems.BR>, ps: List<&2, SpCase>) -> List<&2, SpTwo>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> t:
      match p:
        case SpCase{u, l}:
          SpTwo{GMatch.bc(GItems.BSet{False{}, True{}, rs}, u), GMatch.bc(GItems.BSet{False{}, True{}, rs}, l)} <> sp_folded(rs, t)

def sp_either(+rs: List<&2, GItems.BR>, ps: List<&2, SpCase>) -> List<&2, SpTwo>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> t:
      match p:
        case SpCase{+u, +l}:
          SpTwo{Bool.or(sp_unfolded(rs, u), sp_unfolded(rs, l)), Bool.or(sp_unfolded(rs, l), sp_unfolded(rs, u))} <> sp_either(rs, t)

def sp_lang(bs: List<&2, U32>, its: List<&2, GItems.It>) -> Bool:
  match bs:
    case Nil{}:
      match its:
        case Nil{}:
          True{}
        case i <> k:
          match i:
            case GItems.One{c}:
              False{}
            case GItems.Star{c}:
              sp_lang(Nil{}, k)
    case +x <> +t:
      match its:
        case Nil{}:
          False{}
        case i <> +k:
          match i:
            case GItems.One{c}:
              Bool.and(GMatch.bc(c, x), sp_lang(t, k))
            case GItems.Star{+c}:
              Bool.or(sp_lang(x <> t, k), Bool.and(GMatch.bc(c, x), sp_lang(t, GItems.Star{c} <> k)))

def sp_ones(bs: List<&2, U32>) -> List<&2, GItems.BR>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> t:
      GItems.BR{b, b} <> sp_ones(t)

def sp_head(bs: List<&2, U32>) -> U32:
  match bs:
    case Nil{}:
      0
    case b <> t:
      b

def sp_last(bs: List<&2, U32>, d: U32) -> U32:
  match bs:
    case Nil{}:
      d
    case b <> t:
      sp_last(t, b)

def sp_rg(same: Bool, +bl: List<&2, U32>, +bh: List<&2, U32>) -> List<&2, GItems.BR>:
  match same:
    case True{}:
      sp_ones(bl)
    case False{}:
      List.append(&2, GItems.BR, sp_ones(List.take(&2, U32, bl, Nat.sub(List.length(&2, U32, bl), 1n))), GItems.BR{sp_last(bl, 0), sp_head(bh)} <> sp_ones(List.drop(&2, U32, bh, 1n)))

def sp_rgs(rs: List<&2, GParse.Rg>) -> List<&2, GItems.BR>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match r:
        case GParse.Rg{lo, hi}:
          +l = Char.to_u32(lo)
          +h = Char.to_u32(hi)
          List.append(&2, GItems.BR, sp_rg(U32.is_eq(l, h), GItems.utf8(l, Nil{}), GItems.utf8(h, Nil{})), sp_rgs(t))

def sp_utf8_len(one: Bool, two: Bool, three: Bool) -> Nat:
  match one:
    case True{}:
      1n
    case False{}:
      match two:
        case True{}:
          2n
        case False{}:
          match three:
            case True{}:
              3n
            case False{}:
              4n

def sp_m(+o: GItems.Opts, ts: List<&2, GParse.Tok>, +bs: List<&2, U32>) -> Bool:
  GMatch.any_full(bs, GItems.items(o, GParse.Glob{[ts], False{}}))

def sp_branches(+o: GItems.Opts, xs: List<&2, List<&2, GParse.Tok>>, +bs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case ts <> r:
      Bool.or(sp_m(o, ts, bs), sp_branches(o, r, bs))

def sp_split(+o: GItems.Opts, +t: GParse.Tok, +ts: List<&2, GParse.Tok>, +bs: List<&2, U32>, i: Nat) -> Bool:
  match i:
    case 0n:
      Bool.and(sp_m(o, [t], Nil{}), sp_m(o, ts, bs))
    case 1n++j:
      Bool.or(Bool.and(sp_m(o, [t], List.take(&2, U32, bs, 1n+j)), sp_m(o, ts, List.drop(&2, U32, bs, 1n+j))), sp_split(o, t, ts, bs, j))

def sp_free(sep: Bool, +x: U32) -> Bool:
  Bool.or(Bool.not(sep), Bool.not(U32.is_eq(x, 47)))

def sp_one_free(+sep: Bool, bs: List<&2, U32>) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.and(sp_free(sep, x), List.is_empty(&2, U32, t))

def sp_all_free(+sep: Bool, bs: List<&2, U32>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(sp_free(sep, x), sp_all_free(sep, t))

def sp_slash_first(bs: List<&2, U32>) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case x <> t:
      U32.is_eq(x, 47)

def sp_slash_last(bs: List<&2, U32>) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case x <> t:
      match t:
        case Nil{}:
          U32.is_eq(x, 47)
        case y <> u:
          sp_slash_last(y <> u)

def sp_one_of(k: GItems.BC, bs: List<&2, U32>) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.and(GMatch.bc(k, x), List.is_empty(&2, U32, t))

def sp_same(cs: List<&2, U32>, bs: List<&2, U32>) -> Bool:
  match cs:
    case Nil{}:
      List.is_empty(&2, U32, bs)
    case b <> r:
      match bs:
        case Nil{}:
          False{}
        case x <> t:
          Bool.and(U32.is_eq(x, b), sp_same(r, t))

def sp_same_fold(cs: List<&2, U32>, bs: List<&2, U32>) -> Bool:
  match cs:
    case Nil{}:
      List.is_empty(&2, U32, bs)
    case +b <> r:
      match bs:
        case Nil{}:
          False{}
        case x <> t:
          Bool.and(GMatch.bc(GItems.BSet{False{}, True{}, [GItems.BR{b, b}]}, x), sp_same_fold(r, t))

def sp_parsed_hit(+o: GItems.Opts, r: Result<&2, &2, GParse.Err, GParse.Glob>, +s: String) -> Bool:
  match r:
    case Fail{e}:
      False{}
    case Done{g}:
      GMatch.matches(o, g, s)

def sp_pat_hit(+o: GItems.Opts, ps: List<&2, String>, +s: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> r:
      Bool.or(sp_parsed_hit(o, GParse.parse(p), s), sp_pat_hit(o, r, s))

def sp_texts_hit(+o: GItems.Opts, +ps: List<&2, String>, ss: List<&2, String>) -> Bool:
  match ss:
    case Nil{}:
      False{}
    case s <> r:
      Bool.or(sp_pat_hit(o, ps, s), sp_texts_hit(o, ps, r))

def sp_sum(ks: List<&2, Nat>) -> Nat:
  match ks:
    case Nil{}:
      0n
    case k <> r:
      Nat.add(k, sp_sum(r))

def sp_group(xs: List<&2, String>, +ks: List<&2, Nat>, +j: Nat) -> List<&2, String>:
  List.take(&2, String, List.drop(&2, String, xs, sp_sum(List.take(&2, Nat, ks, j))), Maybe.default(&2, Nat, List.get(&2, Nat, ks, j), 0n))

def sp_entry(+path: String, dir: Bool) -> String:
  match dir:
    case True{}:
      String.append(path, "/")
    case False{}:
      path

type SpEnt is Data:
  SpEnt{path: String, dir: Bool}

def sp_entries(es: List<&2, SpEnt>) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> r:
      match e:
        case SpEnt{path, dir}:
          sp_entry(path, dir) <> sp_entries(r)

def sp_ends_slash(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      match t:
        case SNil{}:
          U32.is_eq(Char.to_u32(c), 47)
        case SCon{d, u}:
          sp_ends_slash(SCon{d, u})

def sp_entries_ok(es: List<&2, SpEnt>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> r:
      match e:
        case SpEnt{path, dir}:
          Bool.and(Bool.or(dir, Bool.not(sp_ends_slash(path))), sp_entries_ok(r))

def sp_ig_hit(+p: String, +s: String) -> Bool:
  sp_parsed_hit(GItems.Opts{True{}, False{}}, GParse.parse(p), s)

def sp_ig_after(+p: String, s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, +t}:
      Bool.or(Bool.and(U32.is_eq(Char.to_u32(c), 47), sp_ig_hit(p, t)), sp_ig_after(p, t))

def sp_ig_some(b: Bool, v: Bool) -> Maybe<&2, Bool>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      None{}

def sp_ig_glob(+p: String, +c: Nat, +path: String, dir: Bool) -> Maybe<&2, Bool>:
  +skip = Bool.and(Nat.is_le(4n, c), Bool.not(dir))
  +hit = Bool.or(sp_ig_hit(p, path), Bool.and(Bool.not(Nat.is_eq(Nat.mod(c, 2n), 1n)), sp_ig_after(p, path)))
  sp_ig_some(Bool.and(Bool.not(skip), hit), Bool.not(Nat.is_eq(Nat.mod(Nat.div(c, 2n), 2n), 1n)))

def sp_ig_rule.k(glob: Bool, all: Bool, +p: String, +c: Nat, +path: String, dir: Bool) -> Maybe<&2, Bool>:
  match glob:
    case True{}:
      sp_ig_glob(p, c, path, dir)
    case False{}:
      sp_ig_some(Bool.and(all, String.starts_with(path, p)), True{})

def sp_ig_rule(+p: String, +c: Nat, +path: String, dir: Bool) -> Maybe<&2, Bool>:
  sp_ig_rule.k(Nat.is_lt(c, 8n), Nat.is_eq(c, 8n), p, c, path, dir)

def sp_ig_pick(m: Maybe<&2, Bool>, b: Bool) -> Bool:
  match m:
    case None{}:
      b
    case Some{v}:
      v

def sp_ig_merge(+p: String, +c: Nat, es: List<&2, SpEnt>, bs: List<&2, Bool>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> r:
      match e:
        case SpEnt{path, dir}:
          match bs:
            case Nil{}:
              Nil{}
            case b <> t:
              sp_ig_pick(sp_ig_rule(p, c, path, dir), b) <> sp_ig_merge(p, c, r, t)

def sp_falses(es: List<&2, String>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> r:
      False{} <> sp_falses(r)

def sp_ws(c: Char) -> Bool:
  +x = Char.to_u32(c)
  Bool.or(Bool.and(U32.is_le(9, x), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_le(8192, x), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def sp_all_ws(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sp_ws(c), sp_all_ws(t))

def sp_last_kept(t: String, c: Char) -> Bool:
  match t:
    case SNil{}:
      Bool.not(sp_ws(c))
    case SCon{d, u}:
      sp_last_kept(u, d)

def sp_trimmed(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+c, t}:
      Bool.and(Bool.not(sp_ws(c)), sp_last_kept(t, c))

def sp_wild(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      +x = Char.to_u32(c)
      Bool.or(Bool.or(U32.is_eq(x, 42), Bool.or(U32.is_eq(x, 63), U32.is_eq(x, 91))), sp_wild(t))

def sp_no_slash(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(U32.is_eq(Char.to_u32(c), 47)), sp_no_slash(t))

def sp_allow.k(blank: Bool, wild: Bool, +sel: String, +p: String) -> Bool:
  match blank:
    case True{}:
      False{}
    case False{}:
      match wild:
        case True{}:
          +o = {GItems.Opts{False{}, False{}} : GItems.Opts}
          Bool.or(sp_parsed_hit(o, GParse.parse(p), sel), sp_parsed_hit(o, GParse.parse(p), GQuery.bare(sel)))
        case False{}:
          Bool.or(String.eq(p, sel), String.eq(p, GQuery.bare(sel)))

def sp_allow(+sel: String, +p: String) -> Bool:
  sp_allow.k(String.is_empty(p), sp_wild(p), sel, p)

def sp_plain(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      +x = Char.to_u32(c)
      Bool.and(Bool.not(Bool.or(U32.is_eq(x, 42), Bool.or(U32.is_eq(x, 63), Bool.or(U32.is_eq(x, 91), Bool.or(U32.is_eq(x, 123), Bool.or(U32.is_eq(x, 125), Bool.or(U32.is_eq(x, 44), U32.is_eq(x, 92)))))))), sp_plain(t))

def sp_lits(s: String) -> List<&2, GParse.Tok>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      GParse.TLit{c} <> sp_lits(t)

law glob_class_in_range:
  for +pre: List<&2, GItems.BR>
  for +lo: U32
  for +hi: U32
  for +post: List<&2, GItems.BR>
  for +x: U32
  for h: {Bool.and(U32.is_le(lo, x), U32.is_le(x, hi)) == True{} : Bool}
  {GMatch.bc(GItems.BSet{False{}, False{}, List.append(&2, GItems.BR, pre, GItems.BR{lo, hi} <> post)}, x) == True{} : Bool}

law glob_class_in_range_exact:
  for +rs: List<&2, GItems.BR>
  for +x: U32
  for h: {GMatch.bc(GItems.BSet{False{}, False{}, rs}, x) == True{} : Bool}
  exs pre: List<&2, GItems.BR>
  exs lo: U32
  exs hi: U32
  exs post: List<&2, GItems.BR>
  {rs == List.append(&2, GItems.BR, pre, GItems.BR{lo, hi} <> post) : List<&2, GItems.BR>} & {Bool.and(U32.is_le(lo, x), U32.is_le(x, hi)) == True{} : Bool}

law glob_class_negated:
  for +fold: Bool
  for +rs: List<&2, GItems.BR>
  for +x: U32
  {GMatch.bc(GItems.BSet{True{}, fold, rs}, x) == Bool.not(GMatch.bc(GItems.BSet{False{}, fold, rs}, x)) : Bool} & {(GMatch.bc(GItems.BAny{}, x), GMatch.bc(GItems.BNotSl{}, x)) == (GMatch.bc(GItems.BSet{True{}, False{}, Nil{}}, x), GMatch.bc(GItems.BSet{True{}, False{}, [GItems.BR{47, 47}]}, x)) : Bool & Bool}

law glob_class_fold_letters:
  for +rs: List<&2, GItems.BR>
  {sp_folded(rs, sp_case_pairs()) == sp_either(rs, sp_case_pairs()) : List<&2, SpTwo>}

law glob_class_fold_other:
  for +neg: Bool
  for +rs: List<&2, GItems.BR>
  for +x: U32
  for h: {sp_letter(x) == False{} : Bool}
  {GMatch.bc(GItems.BSet{neg, True{}, rs}, x) == GMatch.bc(GItems.BSet{neg, False{}, rs}, x) : Bool}

law glob_class_range_bytes:
  for +rs: List<&2, GParse.Rg>
  {GItems.rgs(rs) == sp_rgs(rs) : List<&2, GItems.BR>}

law glob_full:
  for +bs: List<&2, U32>
  for +its: List<&2, GItems.It>
  {GMatch.full(bs, its) == sp_lang(bs, its) : Bool}

law glob_match_branches:
  for +o: GItems.Opts
  for +xs: List<&2, List<&2, GParse.Tok>>
  for +s: String
  {GMatch.matches(o, GParse.Glob{xs, False{}}, s) == sp_branches(o, xs, GItems.bytes(s)) : Bool} & {GMatch.matches(o, GParse.Glob{xs, True{}}, s) == True{} : Bool}

law glob_match_sequence:
  for +o: GItems.Opts
  for +t: GParse.Tok
  for +ts: List<&2, GParse.Tok>
  for +bs: List<&2, U32>
  {(sp_m(o, Nil{}, bs), sp_m(o, t <> ts, bs)) == (List.is_empty(&2, U32, bs), sp_split(o, t, ts, bs, List.length(&2, U32, bs))) : Bool & Bool}

law glob_token_literal:
  for +sep: Bool
  for +c: Char
  for +bs: List<&2, U32>
  {(sp_m(GItems.Opts{sep, False{}}, [GParse.TLit{c}], bs), sp_m(GItems.Opts{sep, True{}}, [GParse.TLit{c}], bs)) == (sp_same(GItems.utf8(Char.to_u32(c), Nil{}), bs), sp_same_fold(GItems.utf8(Char.to_u32(c), Nil{}), bs)) : Bool & Bool}

law glob_token_wild:
  for +sep: Bool
  for +fold: Bool
  for +bs: List<&2, U32>
  {(sp_m(GItems.Opts{sep, fold}, [GParse.TAny{}], bs), sp_m(GItems.Opts{sep, fold}, [GParse.TZom{}], bs)) == (sp_one_free(sep, bs), sp_all_free(sep, bs)) : Bool & Bool}

law glob_token_recursive:
  for +o: GItems.Opts
  for +bs: List<&2, U32>
  {(sp_m(o, [GParse.TRPre{}], bs), sp_m(o, [GParse.TRSuf{}], bs), sp_m(o, [GParse.TRZom{}], bs)) == (Bool.or(List.is_empty(&2, U32, bs), sp_slash_last(bs)), sp_slash_first(bs), Bool.and(sp_slash_first(bs), sp_slash_last(bs))) : Bool & Bool & Bool}

law glob_token_class:
  for +sep: Bool
  for +fold: Bool
  for +neg: Bool
  for +rs: List<&2, GParse.Rg>
  for +bs: List<&2, U32>
  {sp_m(GItems.Opts{sep, fold}, [GParse.TCls{neg, rs}], bs) == sp_one_of(GItems.BSet{neg, fold, GItems.rgs(rs)}, bs) : Bool}

law glob_queries_count:
  for +o: GItems.Opts
  for +ps: List<&2, String>
  for +ss: List<&2, String>
  for +ks: List<&2, Nat>
  {(List.length(&2, Bool, GQuery.match_groups(o, ps, ss, ks)), List.length(&2, Bool, GQuery.rules(ks, o, ps, ss))) == (List.length(&2, Nat, ks), List.length(&2, Nat, ks)) : Nat & Nat}

law glob_groups_each:
  for +o: GItems.Opts
  for +ps: List<&2, String>
  for +ss: List<&2, String>
  for +ks: List<&2, Nat>
  for +j: Nat
  for h: {Nat.is_lt(j, List.length(&2, Nat, ks)) == True{} : Bool}
  {List.get(&2, Bool, GQuery.match_groups(o, ps, ss, ks), j) == Some{sp_texts_hit(o, ps, sp_group(ss, ks, j))} : Maybe<&2, Bool>}

law glob_rules_each:
  for +ks: List<&2, Nat>
  for +o: GItems.Opts
  for +ps: List<&2, String>
  for +ss: List<&2, String>
  for +j: Nat
  for h: {Nat.is_lt(j, List.length(&2, Nat, ks)) == True{} : Bool}
  {List.get(&2, Bool, GQuery.rules(ks, o, ps, ss), j) == Some{sp_texts_hit(o, sp_group(ps, ks, j), ss)} : Maybe<&2, Bool>}

law glob_ignore_last_wins:
  for +ps: List<&2, String>
  for +cs: List<&2, Nat>
  for +p: String
  for +c: Nat
  for +es: List<&2, SpEnt>
  for h: {Bool.and(Nat.is_eq(List.length(&2, String, ps), List.length(&2, Nat, cs)), sp_entries_ok(es)) == True{} : Bool}
  {(GQuery.ignored(List.append(&2, String, ps, [p]), List.append(&2, Nat, cs, [c]), sp_entries(es)), GQuery.ignored(Nil{}, Nil{}, sp_entries(es))) == (sp_ig_merge(p, c, es, GQuery.ignored(ps, cs, sp_entries(es))), sp_falses(sp_entries(es))) : List<&2, Bool> & List<&2, Bool>}

law glob_ignore_pairs:
  for +ps: List<&2, String>
  for +cs: List<&2, Nat>
  for +es: List<&2, String>
  {GQuery.ignored(ps, cs, es) == GQuery.ignored(List.take(&2, String, ps, List.length(&2, Nat, cs)), List.take(&2, Nat, cs, List.length(&2, String, ps)), es) : List<&2, Bool>}

law glob_ignore_example:
  {(GQuery.ignored(["venv", "a/*.md", "x", "keep.md", "sub/"], [0n, 1n, 4n, 2n, 8n], ["venv/", "x/venv", "a/b.md", "a/c/b.md", "keep.md", "venv", "sub/z", "x/", "x"]), GQuery.ignored(["venv", "build", "keep", "sub/"], [0n, 4n, 2n, 8n], ["a/venv/", "build", "build/", "keep", "sub/x"])) == ([True{}, True{}, True{}, False{}, False{}, True{}, True{}, True{}, False{}], [True{}, False{}, True{}, False{}, True{}]) : List<&2, Bool> & List<&2, Bool>}

law glob_allow_list:
  for +sel: String
  for +ps: List<&2, String>
  for +qs: List<&2, String>
  {(GQuery.allowed(sel, List.append(&2, String, ps, qs)), GQuery.allowed(sel, Nil{})) == (Bool.or(GQuery.allowed(sel, ps), GQuery.allowed(sel, qs)), False{}) : Bool & Bool}

law glob_allow_one:
  for +sel: String
  for +w1: String
  for +p: String
  for +w2: String
  for h: {Bool.and(sp_all_ws(w1), Bool.and(sp_trimmed(p), sp_all_ws(w2))) == True{} : Bool}
  {GQuery.allowed(sel, [String.append(w1, String.append(p, w2))]) == sp_allow(sel, p) : Bool}

law glob_allow_bare:
  for +a: String
  for +b: String
  for +s: String
  for h: {Bool.and(sp_no_slash(a), sp_no_slash(s)) == True{} : Bool}
  {(GQuery.bare(String.append(a, SCon{Chr{47}, b})), GQuery.bare(s)) == (b, s) : String & String}

law glob_parse_plain:
  for +s: String
  for h: {sp_plain(s) == True{} : Bool}
  {GParse.parse(s) == Done{GParse.Glob{[sp_lits(s)], False{}}} : Result<&2, &2, GParse.Err, GParse.Glob>}

law glob_parse_example:
  {[GParse.parse("a?*"), GParse.parse("**/a"), GParse.parse("a/**"), GParse.parse("a/**/b"), GParse.parse("**"), GParse.parse("a**"), GParse.parse("[!]a-]"), GParse.parse("[a-]"), GParse.parse("\\*,"), GParse.parse("{a,}b"), GParse.parse("{,}"), GParse.parse("{a,b/**}")] == [Done{GParse.Glob{[[GParse.TLit{'a'}, GParse.TAny{}, GParse.TZom{}]], False{}}}, Done{GParse.Glob{[[GParse.TRPre{}, GParse.TLit{'a'}]], False{}}}, Done{GParse.Glob{[[GParse.TLit{'a'}, GParse.TRSuf{}]], False{}}}, Done{GParse.Glob{[[GParse.TLit{'a'}, GParse.TRZom{}, GParse.TLit{'b'}]], False{}}}, Done{GParse.Glob{[[GParse.TRPre{}]], True{}}}, Done{GParse.Glob{[[GParse.TLit{'a'}, GParse.TZom{}, GParse.TZom{}]], False{}}}, Done{GParse.Glob{[[GParse.TCls{True{}, [GParse.Rg{']', ']'}, GParse.Rg{'a', 'a'}, GParse.Rg{'-', '-'}]}]], False{}}}, Done{GParse.Glob{[[GParse.TCls{False{}, [GParse.Rg{'a', 'a'}, GParse.Rg{'-', '-'}]}]], False{}}}, Done{GParse.Glob{[[GParse.TLit{'*'}, GParse.TLit{','}]], False{}}}, Done{GParse.Glob{[[GParse.TLit{'a'}, GParse.TLit{'b'}]], False{}}}, Done{GParse.Glob{[Nil{}], False{}}}, Done{GParse.Glob{[[GParse.TLit{'a'}], [GParse.TLit{'b'}, GParse.TRSuf{}]], False{}}}] : List<&2, Result<&2, &2, GParse.Err, GParse.Glob>>}

law glob_parse_error_example:
  {[GQuery.check("a["), GQuery.check("[z-a]"), GQuery.check("a}"), GQuery.check("{a"), GQuery.check("a\\"), GQuery.check("[b-a]}")] == [Some{GParse.EClass{}}, Some{GParse.ERange{'z', 'a'}}, Some{GParse.EUnopened{}}, Some{GParse.EUnclosed{}}, Some{GParse.EEscape{}}, Some{GParse.ERange{'b', 'a'}}] : List<&2, Maybe<&2, GParse.Err>>}

law glob_utf8_example:
  {[GItems.utf8(97, Nil{}), GItems.utf8(233, Nil{}), GItems.utf8(8364, Nil{}), GItems.utf8(128512, Nil{})] == [[97], [195, 169], [226, 130, 172], [240, 159, 152, 128]] : List<&2, List<&2, U32>>}

def sp_sep1(p: String, t: String) -> List<&2, Bool>:
  GQuery.match_groups(GItems.Opts{True{}, False{}}, [p], [t], [1n])

law glob_parse_edge_example:
  {[sp_sep1("a/**b", "a/x/yb"), sp_sep1("**a", "xb"), sp_sep1("{a,**/b}", "b"), sp_sep1("{**/b}", "b"), sp_sep1("[^a]", "b"), sp_sep1("a/**/**/b", "a/xb"), sp_sep1("*", "/a"), sp_sep1("**/-*{,}**", "}"), sp_sep1("{a,b}**/[!a]*", "a,b"), sp_sep1("*/**a", "/}"), sp_sep1("**,**", "^"), sp_sep1("a[!a]", "a-"), sp_sep1("[]],b]", ","), sp_sep1("a/**b", "a/xb")] == [[False{}], [False{}], [True{}], [True{}], [True{}], [False{}], [False{}], [False{}], [False{}], [False{}], [False{}], [True{}], [False{}], [True{}]] : List<&2, List<&2, Bool>>}

law glob_parse_edge_nosep_example:
  {[GQuery.match_groups(GItems.Opts{False{}, False{}}, ["**[a-c],a{,}**"], ["a/b"], [1n]), GQuery.match_groups(GItems.Opts{False{}, False{}}, ["**/**.**"], ["/a!"], [1n]), GQuery.match_groups(GItems.Opts{False{}, False{}}, ["**^"], ["b"], [1n]), GQuery.match_groups(GItems.Opts{False{}, False{}}, ["[!a]**/"], [","], [1n])] == [[False{}], [False{}], [False{}], [False{}]] : List<&2, List<&2, Bool>>}

law glob_utf8_boundary_example:
  {([GItems.utf8(127, Nil{}), GItems.utf8(128, Nil{}), GItems.utf8(2047, Nil{}), GItems.utf8(2048, Nil{}), GItems.utf8(65535, Nil{}), GItems.utf8(65536, Nil{}), GItems.utf8(1114111, Nil{})], [sp_sep1("??", SCon{Chr{2048}, SNil{}}), sp_sep1("?", SCon{Chr{128512}, SNil{}}), sp_sep1("??", SCon{Chr{2047}, SNil{}})]) == ([[127], [194, 128], [223, 191], [224, 160, 128], [239, 191, 191], [240, 144, 128, 128], [244, 143, 191, 191]], [[False{}], [False{}], [True{}]]) : List<&2, List<&2, U32>> & List<&2, List<&2, Bool>>}

law glob_bytes_append:
  for +a: String
  for +b: String
  for +c: Char
  {(GItems.bytes(String.append(a, b)), GItems.bytes(SCon{c, SNil{}}), GItems.bytes("")) == (List.append(&2, U32, GItems.bytes(a), GItems.bytes(b)), GItems.utf8(Char.to_u32(c), Nil{}), Nil{}) : List<&2, U32> & List<&2, U32> & List<&2, U32>}

law glob_utf8_layout:
  for +x: U32
  for +rest: List<&2, U32>
  {(List.length(&2, U32, GItems.utf8(x, Nil{})), GItems.utf8(x, rest)) == (sp_utf8_len(U32.is_lt(x, 128), U32.is_lt(x, 2048), U32.is_lt(x, 65536)), List.append(&2, U32, GItems.utf8(x, Nil{}), rest)) : Nat & List<&2, U32>}

law glob_utf8_ascii:
  for +x: U32
  for +rest: List<&2, U32>
  for h: {U32.is_lt(x, 128) == True{} : Bool}
  {GItems.utf8(x, rest) == x <> rest : List<&2, U32>}

law glob_star_example:
  {[sp_sep1("x{**/a}", "xa"), sp_sep1("x{**/a}", "xb/a"), sp_sep1("{a/**,b}", "a/x/y"), sp_sep1("**a", "x/a"), sp_sep1("a/**b", "a/xb"), sp_sep1("**/**", "a"), sp_sep1("a/**/**", "a/b/c"), sp_sep1("{**/}", "a"), sp_sep1("**/{}", "a"), sp_sep1("**/", "a")] == [[True{}], [True{}], [True{}], [False{}], [True{}], [True{}], [True{}], [False{}], [False{}], [True{}]] : List<&2, List<&2, Bool>>}

law glob_escape_star_example:
  {[sp_sep1("{a\\,**}", "a/b"), sp_sep1("{a\\,**}", "a,b"), sp_sep1("{a\\{**}", "a/b"), sp_sep1("{a\\{**}", "a{b"), sp_sep1("{a-**}", "a-b"), sp_sep1("{a|**}", "a|b")] == [[True{}], [False{}], [True{}], [False{}], [True{}], [True{}]] : List<&2, List<&2, Bool>>}

law glob_group_class_example:
  {[sp_sep1("{a,{,}}b", "b"), sp_sep1("{a,{b,c}}d", "cd"), sp_sep1("{a,b},c", "a,c"), sp_sep1("{a,b},c", "b,c"), sp_sep1("[a-c-e]", "d"), sp_sep1("[--0]", "/"), sp_sep1("[\\]]", "\\]"), sp_sep1("[]a]", "]")] == [[False{}], [True{}], [True{}], [True{}], [True{}], [True{}], [True{}], [True{}]] : List<&2, List<&2, Bool>>}

law glob_error_order_example:
  {[GQuery.check("[z--]"), GQuery.check("[]"), GQuery.check("[a\\"), GQuery.check("{a\\"), GQuery.check("{[a"), GQuery.check("a}["), GQuery.check("{a,b}}")] == [Some{GParse.ERange{'z', '-'}}, Some{GParse.EClass{}}, Some{GParse.EClass{}}, Some{GParse.EEscape{}}, Some{GParse.EClass{}}, Some{GParse.EUnopened{}}, Some{GParse.EUnopened{}}] : List<&2, Maybe<&2, GParse.Err>>}

law glob_match_example:
  {[GQuery.match_groups(GItems.Opts{True{}, False{}}, ["*.rs", "**/*.md", "??", "[a"], ["src/main.rs", "main.rs", "a/b/c.md", "é", "README.MD", "x"], [1n, 1n, 1n, 1n, 2n]), GQuery.match_groups(GItems.Opts{True{}, True{}}, ["*.md"], ["README.MD"], [1n]), GQuery.match_groups(GItems.Opts{False{}, False{}}, ["{,a}b", "a/**"], ["b", "a"], [1n, 1n])] == [[False{}, True{}, True{}, True{}, False{}], [True{}], [False{}, False{}]] : List<&2, List<&2, Bool>>}

law glob_allow_example:
  {[GQuery.allowed("p/i/g", ["p/i/g"]), GQuery.allowed("p/i/g", ["i/g"]), GQuery.allowed("p/i/g", ["g"]), GQuery.allowed("p/i/g", ["p/*"]), GQuery.allowed("p/i/g", [" i/* "]), GQuery.allowed("z/g", ["p/*"]), GQuery.allowed("z/g5", ["z/g?"]), GQuery.allowed("p/i/g", []), GQuery.allowed("p/i/g", ["  "]), GQuery.allowed("p/i/g", ["["])] == [True{}, True{}, False{}, True{}, True{}, False{}, True{}, False{}, False{}, False{}] : List<&2, Bool>}

def sp_utf8.cont(+x: U32, k: Nat) -> U32:
  U32.or(128, U32.and(U32.shrn(x, k), 63))

def sp_utf8.conts(+n: Nat, +x: U32, rest: List<&2, U32>) -> List<&2, U32>:
  match n:
    case 0n:
      rest
    case 1n+m:
      sp_utf8.cont(x, Nat.mul(6n, m)) <> sp_utf8.conts(m, x, rest)

def sp_utf8.at(n: Nat, +x: U32, rest: List<&2, U32>) -> List<&2, U32>:
  match n:
    case 0n:
      x <> rest
    case 1n:
      U32.or(192, U32.shrn(x, 6n)) <> sp_utf8.conts(1n, x, rest)
    case 2n:
      U32.or(224, U32.shrn(x, 12n)) <> sp_utf8.conts(2n, x, rest)
    case 3n+k:
      U32.or(240, U32.shrn(x, 18n)) <> sp_utf8.conts(3n, x, rest)

def sp_utf8.more(one: Bool, two: Bool, three: Bool) -> Nat:
  match one:
    case True{}:
      0n
    case False{}:
      match two:
        case True{}:
          1n
        case False{}:
          match three:
            case True{}:
              2n
            case False{}:
              3n

def sp_utf8(+x: U32, rest: List<&2, U32>) -> List<&2, U32>:
  sp_utf8.at(sp_utf8.more(U32.is_lt(x, 128), U32.is_lt(x, 2048), U32.is_lt(x, 65536)), x, rest)

law glob_utf8:
  for +x: U32
  for +rest: List<&2, U32>
  {GItems.utf8(x, rest) == sp_utf8(x, rest) : List<&2, U32>}
