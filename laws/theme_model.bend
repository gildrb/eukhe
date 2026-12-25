import Base
import ../bend/color.bend as Co
import ../bend/theme/file.bend as TFile
import ../bend/theme/token.bend as TToken
import ../bend/theme/reader.bend as TReader
import ../bend/theme/palette.bend as TPalette
import ../bend/theme/name.bend as TName
import ../spec/theme/model.bend as Tm
import ../spec/theme/rules.bend as Ts
import ../bend/theme/bundled.bend as TBundled

law theme_tok_get_append:
  for xs: List<&2, TFile.Ent>
  for +ys: List<&2, TFile.Ent>
  for +t: U32
  {TToken.get(List.append(&2, TFile.Ent, xs, ys), t) == Maybe.or(&2, TFile.Val, TToken.get(xs, t), TToken.get(ys, t)) : Maybe<&2, TFile.Val>}

law theme_tok_get_one:
  for +k: U32
  for v: TFile.Val
  for +t: U32
  ({U32.is_eq(k, t) == True{} : Bool} -> {TToken.get([TFile.Ent{k, v}], t) == Some{v} : Maybe<&2, TFile.Val>}) & ({U32.is_eq(k, t) == False{} : Bool} -> {TToken.get([TFile.Ent{k, v}], t) == None{} : Maybe<&2, TFile.Val>})

def upto(n: Nat, +i: Nat) -> List<&2, U32>:
  match n:
    case 0n:
      Nil{}
    case 1n+p:
      U32.from_nat(i) <> upto(p, 1n+i)

law theme_toks_range:
  {TToken.toks() == upto(59n, 0n) : List<&2, U32>}

law theme_or_base:
  for -A: Data
  for a: Maybe<&2, A>
  for b: Maybe<&2, A>
  for d: A
  {TPalette.or(A, a, b) == Maybe.or(&2, A, a, b) : Maybe<&2, A>} & {TPalette.or_else(A, a, d) == Maybe.default(&2, A, a, d) : A}

law theme_concrete_of_base:
  for m: Maybe<&2, TFile.Val>
  {TPalette.concrete.of(m) == Maybe.bind(&2, TFile.Val, Co.Rgb, m, v => TToken.concrete(v)) : Maybe<&2, Co.Rgb>}

law theme_concrete_cases:
  for c: Co.Rgb
  for i: U32
  {[TToken.concrete(TFile.Dflt{}), TToken.concrete(TFile.Hex{c}), TToken.concrete(TFile.Idx{i})] == [None{}, Some{c}, Some{Co.ansi256(i)}] : List<&2, Maybe<&2, Co.Rgb>>}

law theme_at_index:
  for +pre: List<&2, Co.Rgb>
  for +c: Co.Rgb
  for post: List<&2, Co.Rgb>
  {TPalette.at(List.append(&2, Co.Rgb, pre, c <> post), List.length(&2, Co.Rgb, pre)) == c : Co.Rgb}

law theme_fill_map_each:
  for +cols: List<&2, TFile.Ent>
  for +bg: Co.Rgb
  for xs: List<&2, U32>
  for +ys: List<&2, U32>
  for t: U32
  {TPalette.fill.map(cols, bg, List.append(&2, U32, xs, ys)) == List.append(&2, Maybe<&2, TFile.Val>, TPalette.fill.map(cols, bg, xs), TPalette.fill.map(cols, bg, ys)) : List<&2, Maybe<&2, TFile.Val>>} & {TPalette.fill.map(cols, bg, [t]) == [TPalette.fill(cols, bg, t)] : List<&2, Maybe<&2, TFile.Val>>}

law theme_vals_each:
  for xs: List<&2, Maybe<&2, TFile.Val>>
  for +ys: List<&2, Maybe<&2, TFile.Val>>
  for v: TFile.Val
  {TPalette.vals(List.append(&2, Maybe<&2, TFile.Val>, xs, ys)) == List.append(&2, TFile.Val, TPalette.vals(xs), TPalette.vals(ys)) : List<&2, TFile.Val>} & {[TPalette.vals([Some{v}]), TPalette.vals([None{}])] == [[v], [TFile.Dflt{}]] : List<&2, List<&2, TFile.Val>>}

law theme_complete_each:
  for xs: List<&2, Maybe<&2, TFile.Val>>
  for +ys: List<&2, Maybe<&2, TFile.Val>>
  for v: TFile.Val
  {TPalette.complete(List.append(&2, Maybe<&2, TFile.Val>, xs, ys)) == Bool.and(TPalette.complete(xs), TPalette.complete(ys)) : Bool} & {[TPalette.complete([Some{v}]), TPalette.complete([None{}])] == [True{}, False{}] : List<&2, Bool>}

law theme_dflt_forge:
  {List.get(&2, TName.Cand, TName.builtins(), U32.to_nat(TName.dflt())) == Some{TName.Cand{"forge", True{}, TName.dflt()}} : Maybe<&2, TName.Cand>}

law theme_valid_missing:
  for nm: String
  for +cols: List<&2, TFile.Ent>
  for pg: Maybe<&2, Co.Rgb>
  for cd: Maybe<&2, Co.Rgb>
  for io: Maybe<&2, Co.Rgb>
  {TToken.valid(TFile.Th{nm, cols, pg, cd, io}) == List.is_empty(&2, U32, TReader.missing(cols)) : Bool}

law theme_vals_example:
  {TPalette.vals([Some{TFile.Idx{3}}, None{}, Some{TFile.Hex{Co.Rgb{1, 2, 3}}}]) == [TFile.Idx{3}, TFile.Dflt{}, TFile.Hex{Co.Rgb{1, 2, 3}}] : List<&2, TFile.Val>}

def blank.keep(keep: Bool, t: U32, rest: List<&2, TFile.REnt>) -> List<&2, TFile.REnt>:
  match keep:
    case True{}:
      TFile.REnt{"k", Some{t}, TFile.JStr{"", None{}}} <> rest
    case False{}:
      rest

def blank.cols(ts: List<&2, U32>) -> List<&2, TFile.REnt>:
  match ts:
    case Nil{}:
      Nil{}
    case Con{+t, rest}:
      blank.keep(TReader.required(t), t, blank.cols(rest))

def blank() -> TFile.RFile:
  TFile.RFile{"blank", [], blank.cols(TToken.toks()), None{}, None{}, None{}}

law theme_valid_example:
  {Maybe.is_some(&2, TFile.Th, TReader.load(blank())) == True{} : Bool} & {TToken.valid(TFile.Th{"e", [], None{}, None{}, None{}}) == False{} : Bool} & {[TPalette.complete([Some{TFile.Dflt{}}, None{}]), TPalette.complete([Some{TFile.Dflt{}}])] == [False{}, True{}] : List<&2, Bool>}

law theme_valid_accent_only_example:
  {TToken.valid(TFile.Th{"x", [TFile.Ent{0, TFile.Dflt{}}], None{}, None{}, None{}}) == False{} : Bool}

def painted.page(p: TPalette.Parsed) -> Maybe<&2, Co.Rgb>:
  match p:
    case TPalette.Rejected{f}:
      None{}
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      pg

def painted.light(p: TPalette.Parsed) -> Bool:
  match p:
    case TPalette.Rejected{f}:
      False{}
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      l

def blank.paged() -> TFile.RFile:
  TFile.RFile{"paged", [], blank.cols(TToken.toks()), Some{TFile.JStr{"#ffffff", None{}}}, None{}, None{}}

law theme_export_page_example:
  {painted.page(TPalette.parse(blank.paged())) == Some{Co.Rgb{255, 255, 255}} : Maybe<&2, Co.Rgb>} & {painted.light(TPalette.parse(blank.paged())) == True{} : Bool}

law theme_required_spec:
  for +t: U32
  {TReader.required(t) == Tm.required(t) : Bool}

law theme_at_spec:
  for xs: List<&2, Co.Rgb>
  for k: Nat
  {TPalette.at(xs, k) == Ts.get(xs, k) : Co.Rgb}

law theme_tables_spec:
  {[TBundled.table(TBundled.Forge{}), TBundled.table(TBundled.Dark{}), TBundled.table(TBundled.Light{})] == [Tm.forge(), Tm.dark(), Tm.light()] : List<&2, List<&2, Co.Rgb>>}

law theme_load_spec:
  for f: TFile.RFile
  {TReader.load(f) == Tm.loaded(TReader.read(f)) : Maybe<&2, TFile.Th>}

law theme_rename_spec:
  for nm: String
  for cols: List<&2, TFile.Ent>
  for pg: Maybe<&2, Co.Rgb>
  for cd: Maybe<&2, Co.Rgb>
  for io: Maybe<&2, Co.Rgb>
  for n: String
  {TPalette.rename(TFile.Th{nm, cols, pg, cd, io}, n) == TFile.Th{n, cols, pg, cd, io} : TFile.Th}
