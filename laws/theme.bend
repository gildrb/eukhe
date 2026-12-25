import Base
import ../bend/color.bend as Co
import ../bend/wire.bend as Wr
import ../bend/theme/bundled.bend as TBundled
import ../bend/theme/chase.bend as TChase
import ../bend/theme/file.bend as TFile
import ../bend/theme/palette.bend as TPalette
import ../bend/theme/reader.bend as TReader
import ../bend/theme/token.bend as TToken
import ../bend/tui_color.bend as TC
import ../bend/ffi_theme.bend as FTh
import ./base.bend as LawsBase
import ../spec/theme/wire.bend as Tw
import ../spec/theme/rules.bend as Ts

law theme_load_valid:
  for r: TFile.RFile
  for -f: TFile.Th
  for loaded: {TReader.load(r) == Some{f} : Maybe<&2, TFile.Th>}
  {TToken.valid(f) == True{} : Bool}

law theme_tokens_complete:
  for f: TFile.Th
  for v: {TToken.valid(f) == True{} : Bool}
  {TPalette.complete(TPalette.palette(f)) == True{} : Bool}

law theme_shipped_legible:
  for s: TBundled.Shipped
  {TBundled.legible(TBundled.table(s)) == True{} : Bool}

law theme_shipped_status_distinct:
  for s: TBundled.Shipped
  {TBundled.status_distinct(TBundled.table(s)) == True{} : Bool}

def th.mem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{y, rest}:
      Bool.or(Nat.is_eq(y, x), th.mem(rest, x))

def th.val(m: Maybe<&2, TFile.Var>) -> Maybe<&2, TFile.Json>:
  match m:
    case None{}:
      None{}
    case Some{v}:
      match v:
        case TFile.Var{nm, j}:
          Some{j}

def th.var(+xs: List<&2, TFile.Var>, i: Nat) -> Maybe<&2, TFile.Json>:
  th.val(List.get(&2, TFile.Var, xs, i))

def th.hex(m: Maybe<&2, Co.Rgb>, s: String) -> TChase.Got:
  match m:
    case None{}:
      TChase.Miss{TFile.BadHex{s}}
    case Some{c}:
      TChase.Hit{TFile.Hex{c}}

def th.num(m: Maybe<&2, U32>, s: String) -> TChase.Got:
  match m:
    case None{}:
      TChase.Miss{TFile.BadValue{s}}
    case Some{i}:
      TChase.Hit{TFile.Idx{i}}

def th.refers(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, rest}:
      Bool.not(Char.is_eq(c, '#'))

def th.lit.of(empty: Bool, +s: String) -> TChase.Got:
  match empty:
    case True{}:
      TChase.Hit{TFile.Dflt{}}
    case False{}:
      th.hex(Co.hex(s), s)

def th.lit(+s: String) -> TChase.Got:
  th.lit.of(String.is_empty(s), s)

def th.last.at(looped: Bool, m: Maybe<&2, TFile.Json>, s: String) -> Maybe<&2, TChase.Got>:
  match looped:
    case True{}:
      Some{TChase.Miss{TFile.Circular{s}}}
    case False{}:
      match m:
        case None{}:
          Some{TChase.Miss{TFile.NotFound{s}}}
        case Some{j}:
          None{}

def th.last.ref(+vars: List<&2, TFile.Var>, +met: List<&2, Nat>, s: String, at: Maybe<&2, Nat>) -> Maybe<&2, TChase.Got>:
  match at:
    case None{}:
      Some{TChase.Miss{TFile.NotFound{s}}}
    case Some{+i}:
      th.last.at(th.mem(met, i), th.var(vars, i), s)

def th.last.str(r: Bool, +vars: List<&2, TFile.Var>, +met: List<&2, Nat>, +s: String, at: Maybe<&2, Nat>) -> Maybe<&2, TChase.Got>:
  match r:
    case True{}:
      th.last.ref(vars, met, s, at)
    case False{}:
      Some{th.lit(s)}

def th.last(+vars: List<&2, TFile.Var>, +met: List<&2, Nat>, j: TFile.Json) -> Maybe<&2, TChase.Got>:
  match j:
    case TFile.JStr{+s, at}:
      th.last.str(th.refers(s), vars, met, s, at)
    case TFile.JNum{+t}:
      Some{th.num(Co.num(t), t)}
    case TFile.JOther{t}:
      Some{TChase.Miss{TFile.BadValue{t}}}

def th.next.at(same: Bool, +vars: List<&2, TFile.Var>, +i: Nat) -> Maybe<&2, TFile.Json>:
  match same:
    case True{}:
      th.var(vars, i)
    case False{}:
      None{}

def th.next.str(r: Bool, +vars: List<&2, TFile.Var>, at: Maybe<&2, Nat>, +i: Nat) -> Maybe<&2, TFile.Json>:
  match r:
    case True{}:
      match at:
        case None{}:
          None{}
        case Some{k}:
          th.next.at(Nat.is_eq(k, i), vars, i)
    case False{}:
      None{}

def th.next(+vars: List<&2, TFile.Var>, j: TFile.Json, +i: Nat) -> Maybe<&2, TFile.Json>:
  match j:
    case TFile.JStr{s, at}:
      th.next.str(th.refers(s), vars, at, i)
    case TFile.JNum{t}:
      None{}
    case TFile.JOther{t}:
      None{}

def th.chain.if(m: Maybe<&2, TFile.Json>, r: Maybe<&2, TChase.Got>) -> Maybe<&2, TChase.Got>:
  match m:
    case None{}:
      None{}
    case Some{v}:
      r

def th.or.json(m: Maybe<&2, TFile.Json>) -> TFile.Json:
  match m:
    case None{}:
      TFile.JOther{""}
    case Some{v}:
      v

def th.chain(p: List<&2, Nat>, +vars: List<&2, TFile.Var>, met: List<&2, Nat>, +j: TFile.Json) -> Maybe<&2, TChase.Got>:
  match p:
    case Nil{}:
      th.last(vars, met, j)
    case Con{+i, rest}:
      +m = th.next(vars, j, i)
      th.chain.if(m, th.chain(rest, vars, i <> met, th.or.json(m)))

def th.fresh(p: List<&2, Nat>, +met: List<&2, Nat>) -> Bool:
  match p:
    case Nil{}:
      True{}
    case Con{+i, rest}:
      Bool.and(Bool.not(th.mem(met, i)), th.fresh(rest, i <> met))

def th.miss(k: String, g: TChase.Got) -> Maybe<&2, TFile.Fault>:
  match g:
    case TChase.Hit{v}:
      None{}
    case TChase.Miss{why}:
      Some{TFile.InColor{k, why}}

def th.fault(+vars: List<&2, TFile.Var>, e: TFile.REnt) -> Maybe<&2, TFile.Fault>:
  match e:
    case TFile.REnt{k, t, j}:
      match t:
        case None{}:
          Some{TFile.Unknown{k}}
        case Some{x}:
          th.miss(k, TChase.chase(vars, j))

def th.none(m: Maybe<&2, TFile.Fault>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      False{}

def th.clean(+vars: List<&2, TFile.Var>, es: List<&2, TFile.REnt>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Con{e, rest}:
      Bool.and(th.none(th.fault(vars, e)), th.clean(vars, rest))

def th.ent.got(t: U32, g: TChase.Got) -> TFile.Ent:
  match g:
    case TChase.Hit{v}:
      TFile.Ent{t, v}
    case TChase.Miss{why}:
      TFile.Ent{0, TFile.Dflt{}}

def th.ent(+vars: List<&2, TFile.Var>, e: TFile.REnt) -> TFile.Ent:
  match e:
    case TFile.REnt{k, t, j}:
      match t:
        case None{}:
          TFile.Ent{0, TFile.Dflt{}}
        case Some{x}:
          th.ent.got(x, TChase.chase(vars, j))

def th.goods(+vars: List<&2, TFile.Var>, es: List<&2, TFile.REnt>) -> List<&2, TFile.Ent>:
  match es:
    case Nil{}:
      Nil{}
    case Con{e, rest}:
      th.ent(vars, e) <> th.goods(vars, rest)

def th.required() -> List<&2, U32>:
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56]

def th.keep(keep: Bool, t: U32, rest: List<&2, U32>) -> List<&2, U32>:
  match keep:
    case True{}:
      t <> rest
    case False{}:
      rest

def th.absent.go(+es: List<&2, TFile.Ent>, ts: List<&2, U32>) -> List<&2, U32>:
  match ts:
    case Nil{}:
      Nil{}
    case Con{+t, rest}:
      th.keep(Bool.not(Maybe.is_some(&2, TFile.Val, TToken.get(es, t))), t, th.absent.go(es, rest))

def th.absent(+es: List<&2, TFile.Ent>) -> List<&2, U32>:
  th.absent.go(es, th.required())

def th.reqs(ts: List<&2, U32>) -> List<&2, U32>:
  match ts:
    case Nil{}:
      Nil{}
    case Con{+t, rest}:
      th.keep(TReader.required(t), t, th.reqs(rest))

def th.hit(g: TChase.Got) -> Bool:
  match g:
    case TChase.Hit{v}:
      True{}
    case TChase.Miss{why}:
      False{}

def th.fine(+vars: List<&2, TFile.Var>, m: Maybe<&2, TFile.Json>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{j}:
      th.hit(TChase.chase(vars, j))

def th.hitc(g: TChase.Got) -> Maybe<&2, Co.Rgb>:
  match g:
    case TChase.Hit{v}:
      TToken.concrete(v)
    case TChase.Miss{why}:
      None{}

def th.bgv(+vars: List<&2, TFile.Var>, m: Maybe<&2, TFile.Json>) -> Maybe<&2, Co.Rgb>:
  match m:
    case None{}:
      None{}
    case Some{j}:
      th.hitc(TChase.chase(vars, j))

def th.vals(p: TPalette.Parsed) -> List<&2, TFile.Val>:
  match p:
    case TPalette.Rejected{x}:
      []
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      vs

def th.tok(p: TPalette.Parsed, k: Nat) -> Maybe<&2, TFile.Val>:
  List.get(&2, TFile.Val, th.vals(p), k)

def th.light(p: TPalette.Parsed) -> Bool:
  match p:
    case TPalette.Rejected{x}:
      False{}
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      l

def th.declared(p: TPalette.Parsed) -> Maybe<&2, Co.Rgb>:
  match p:
    case TPalette.Rejected{x}:
      None{}
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      d

def th.exports(p: TPalette.Parsed) -> List<&2, Maybe<&2, Co.Rgb>>:
  match p:
    case TPalette.Rejected{x}:
      []
    case TPalette.Painted{vs, l, d, pg, cd, io}:
      [pg, cd, io]

def th.builtin.of(light: Bool) -> TBundled.Shipped:
  match light:
    case True{}:
      TBundled.Light{}
    case False{}:
      TBundled.Forge{}

def th.hexs(m: Maybe<&2, Co.Rgb>) -> Maybe<&2, TFile.Val>:
  match m:
    case None{}:
      None{}
    case Some{c}:
      Some{TFile.Hex{c}}

def th.builtin.val(light: Bool, k: Nat) -> Maybe<&2, TFile.Val>:
  th.hexs(List.get(&2, Co.Rgb, TBundled.table(th.builtin.of(light)), k))

def th.paints(m: Maybe<&2, TFile.Val>) -> Maybe<&2, Co.Rgb>:
  match m:
    case None{}:
      None{}
    case Some{v}:
      match v:
        case TFile.Dflt{}:
          None{}
        case TFile.Idx{i}:
          Some{Co.ansi256(i)}
        case TFile.Hex{c}:
          Some{c}

def th.hexed(m: Maybe<&2, TFile.Val>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{v}:
      match v:
        case TFile.Dflt{}:
          False{}
        case TFile.Idx{i}:
          False{}
        case TFile.Hex{c}:
          True{}

def th.part(t: Nat) -> Bool:
  th.mem([1n, 2n, 3n, 24n, 26n, 27n, 42n, 43n, 47n], t)

def th.ground.of(user: Bool, custom: Bool) -> Nat:
  match user:
    case True{}:
      49n
    case False{}:
      match custom:
        case True{}:
          50n
        case False{}:
          57n

def th.ground(+t: Nat) -> Nat:
  th.ground.of(Nat.is_eq(t, 11n), Nat.is_eq(t, 12n))

def th.need.of(none: Bool, part: Bool, +t: Nat) -> Maybe<&2, TBundled.Duo>:
  match none:
    case True{}:
      None{}
    case False{}:
      match part:
        case True{}:
          Some{TBundled.Duo{t, 57n, 3, 1}}
        case False{}:
          Some{TBundled.Duo{t, th.ground(t), 9, 2}}

def th.need(+t: Nat) -> Maybe<&2, TBundled.Duo>:
  th.need.of(Bool.or(Bool.and(Nat.is_le(48n, t), Nat.is_le(t, 57n)), Bool.or(Nat.is_eq(t, 45n), Nat.is_eq(t, 46n))), th.part(t), t)

def th.duo.eq(a: TBundled.Duo, b: TBundled.Duo) -> Bool:
  match a b:
    case TBundled.Duo{f1, g1, n1, d1} TBundled.Duo{f2, g2, n2, d2}:
      Bool.and(Nat.is_eq(f1, f2), Bool.and(Nat.is_eq(g1, g2), Bool.and(U32.is_eq(n1, n2), U32.is_eq(d1, d2))))

def th.duo.in(ps: List<&2, TBundled.Duo>, +d: TBundled.Duo) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case Con{p, rest}:
      Bool.or(th.duo.eq(p, d), th.duo.in(rest, d))

def th.covers(m: Maybe<&2, TBundled.Duo>, +ps: List<&2, TBundled.Duo>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{d}:
      th.duo.in(ps, d)

def th.covered(n: Nat, +t: Nat, +ps: List<&2, TBundled.Duo>) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n+k:
      Bool.and(th.covers(th.need(t), ps), th.covered(k, 1n+t, ps))

def th.apart(+xs: List<&2, Co.Rgb>, a: Nat, b: Nat) -> Bool:
  Bool.not(U32.is_eq(Co.to256(Ts.get(xs, a)), Co.to256(Ts.get(xs, b))))

law theme_chase_chain:
  for +vars: List<&2, TFile.Var>
  for +j: TFile.Json
  for +p: List<&2, Nat>
  for +g: TChase.Got
  for d: {th.fresh(p, []) == True{} : Bool}
  for e: {th.chain(p, vars, [], j) == Some{g} : Maybe<&2, TChase.Got>}
  {TChase.chase(vars, j) == g : TChase.Got}

def th.vs() -> List<&2, TFile.Var>:
  [TFile.Var{"a", TFile.JStr{"b", Some{1n}}}, TFile.Var{"b", TFile.JStr{"#102030", None{}}}, TFile.Var{"c", TFile.JStr{"c", Some{2n}}}, TFile.Var{"d", TFile.JStr{"e", Some{4n}}}, TFile.Var{"e", TFile.JStr{"d", Some{3n}}}, TFile.Var{"f", TFile.JStr{"d", Some{3n}}}]

law theme_chase_example:
  {[TChase.chase(th.vs(), TFile.JStr{"a", Some{0n}}), TChase.chase(th.vs(), TFile.JStr{"c", Some{2n}}), TChase.chase(th.vs(), TFile.JStr{"f", Some{5n}}), TChase.chase(th.vs(), TFile.JStr{"zz", None{}}), TChase.chase(th.vs(), TFile.JStr{"", None{}}), TChase.chase(th.vs(), TFile.JNum{"7"}), TChase.chase(th.vs(), TFile.JNum{"300"}), TChase.chase(th.vs(), TFile.JStr{"#12345", None{}}), TChase.chase(th.vs(), TFile.JOther{"null"})] == [TChase.Hit{TFile.Hex{Co.Rgb{16, 32, 48}}}, TChase.Miss{TFile.Circular{"c"}}, TChase.Miss{TFile.Circular{"d"}}, TChase.Miss{TFile.NotFound{"zz"}}, TChase.Hit{TFile.Dflt{}}, TChase.Hit{TFile.Idx{7}}, TChase.Miss{TFile.BadValue{"300"}}, TChase.Miss{TFile.BadHex{"#12345"}}, TChase.Miss{TFile.BadValue{"null"}}] : List<&2, TChase.Got>}

law theme_read_first_error:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +pre: List<&2, TFile.REnt>
  for +e: TFile.REnt
  for +post: List<&2, TFile.REnt>
  for +pg: Maybe<&2, TFile.Json>
  for +cd: Maybe<&2, TFile.Json>
  for +io: Maybe<&2, TFile.Json>
  for +f: TFile.Fault
  for ok: {th.clean(vars, pre) == True{} : Bool}
  for bad: {th.fault(vars, e) == Some{f} : Maybe<&2, TFile.Fault>}
  {TPalette.parse(TFile.RFile{nm, vars, List.append(&2, TFile.REnt, pre, e <> post), pg, cd, io}) == TPalette.Rejected{f} : TPalette.Parsed}

law theme_required_tokens:
  {th.reqs(TToken.toks()) == th.required() : List<&2, U32>}

law theme_read_missing:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +cols: List<&2, TFile.REnt>
  for +pg: Maybe<&2, TFile.Json>
  for +cd: Maybe<&2, TFile.Json>
  for +io: Maybe<&2, TFile.Json>
  for +t: U32
  for +ts: List<&2, U32>
  for ok: {th.clean(vars, cols) == True{} : Bool}
  for miss: {th.absent(th.goods(vars, cols)) == t <> ts : List<&2, U32>}
  {TPalette.parse(TFile.RFile{nm, vars, cols, pg, cd, io}) == TPalette.Rejected{TFile.Missing{t <> ts}} : TPalette.Parsed}

law theme_missing_absent:
  for +cols: List<&2, TFile.Ent>
  {TReader.missing(cols) == th.absent(cols) : List<&2, U32>}

law theme_read_page:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +cols: List<&2, TFile.REnt>
  for +j: TFile.Json
  for +cd: Maybe<&2, TFile.Json>
  for +io: Maybe<&2, TFile.Json>
  for +why: TFile.Why
  for ok: {th.clean(vars, cols) == True{} : Bool}
  for all: {th.absent(th.goods(vars, cols)) == [] : List<&2, U32>}
  for bad: {TChase.chase(vars, j) == TChase.Miss{why} : TChase.Got}
  {TPalette.parse(TFile.RFile{nm, vars, cols, Some{j}, cd, io}) == TPalette.Rejected{TFile.InExport{TFile.OnPage{}, why}} : TPalette.Parsed}

law theme_read_card:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +cols: List<&2, TFile.REnt>
  for +pg: Maybe<&2, TFile.Json>
  for +j: TFile.Json
  for +io: Maybe<&2, TFile.Json>
  for +why: TFile.Why
  for ok: {th.clean(vars, cols) == True{} : Bool}
  for all: {th.absent(th.goods(vars, cols)) == [] : List<&2, U32>}
  for fine: {th.fine(vars, pg) == True{} : Bool}
  for bad: {TChase.chase(vars, j) == TChase.Miss{why} : TChase.Got}
  {TPalette.parse(TFile.RFile{nm, vars, cols, pg, Some{j}, io}) == TPalette.Rejected{TFile.InExport{TFile.OnCard{}, why}} : TPalette.Parsed}

law theme_read_info:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +cols: List<&2, TFile.REnt>
  for +pg: Maybe<&2, TFile.Json>
  for +cd: Maybe<&2, TFile.Json>
  for +j: TFile.Json
  for +why: TFile.Why
  for ok: {th.clean(vars, cols) == True{} : Bool}
  for all: {th.absent(th.goods(vars, cols)) == [] : List<&2, U32>}
  for fine1: {th.fine(vars, pg) == True{} : Bool}
  for fine2: {th.fine(vars, cd) == True{} : Bool}
  for bad: {TChase.chase(vars, j) == TChase.Miss{why} : TChase.Got}
  {TPalette.parse(TFile.RFile{nm, vars, cols, pg, cd, Some{j}}) == TPalette.Rejected{TFile.InExport{TFile.OnInfo{}, why}} : TPalette.Parsed}

law theme_read_loaded:
  for +nm: String
  for +vars: List<&2, TFile.Var>
  for +cols: List<&2, TFile.REnt>
  for +pg: Maybe<&2, TFile.Json>
  for +cd: Maybe<&2, TFile.Json>
  for +io: Maybe<&2, TFile.Json>
  for ok: {th.clean(vars, cols) == True{} : Bool}
  for all: {th.absent(th.goods(vars, cols)) == [] : List<&2, U32>}
  for fine1: {th.fine(vars, pg) == True{} : Bool}
  for fine2: {th.fine(vars, cd) == True{} : Bool}
  for fine3: {th.fine(vars, io) == True{} : Bool}
  {TReader.read(TFile.RFile{nm, vars, cols, pg, cd, io}) == TReader.Loaded{TFile.Th{nm, th.goods(vars, cols), th.bgv(vars, pg), th.bgv(vars, cd), th.bgv(vars, io)}} : TReader.Read}

law theme_parse_tokens:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  {List.length(&2, TFile.Val, th.vals(TPalette.parse(f))) == 59n : Nat}

law theme_parse_written:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for +i: Nat
  for +v: TFile.Val
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  for lt: {Nat.is_lt(i, 57n) == True{} : Bool}
  for w: {TToken.get(cols, U32.from_nat(i)) == Some{v} : Maybe<&2, TFile.Val>}
  {th.tok(TPalette.parse(f), i) == Some{v} : Maybe<&2, TFile.Val>}

law theme_parse_md:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  for u: {TToken.get(cols, 18) == None{} : Maybe<&2, TFile.Val>}
  {th.tok(TPalette.parse(f), 18n) == th.tok(TPalette.parse(f), 9n) : Maybe<&2, TFile.Val>}

law theme_parse_refinement:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  ({TToken.get(cols, 14) == None{} : Maybe<&2, TFile.Val>} -> {th.tok(TPalette.parse(f), 14n) == th.builtin.val(th.light(TPalette.parse(f)), 14n) : Maybe<&2, TFile.Val>}) & ({TToken.get(cols, 15) == None{} : Maybe<&2, TFile.Val>} -> {th.tok(TPalette.parse(f), 15n) == th.builtin.val(th.light(TPalette.parse(f)), 15n) : Maybe<&2, TFile.Val>})

law theme_parse_foreground:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for +c: Co.Rgb
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  ({th.paints(TToken.get(cols, 58)) == Some{c} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 58n) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>}) & ({th.paints(TToken.get(cols, 58)) == None{} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 58n) == th.builtin.val(th.light(TPalette.parse(f)), 58n) : Maybe<&2, TFile.Val>})

law theme_parse_background:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for +c: Co.Rgb
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  ({th.paints(TToken.get(cols, 57)) == Some{c} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 57n) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>}) & ({th.paints(TToken.get(cols, 57)) == None{} : Maybe<&2, Co.Rgb>} -> {pg == Some{c} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 57n) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>}) & ({th.paints(TToken.get(cols, 57)) == None{} : Maybe<&2, Co.Rgb>} -> {pg == None{} : Maybe<&2, Co.Rgb>} -> {th.paints(TToken.get(cols, 49)) == Some{c} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 57n) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>}) & ({th.paints(TToken.get(cols, 57)) == None{} : Maybe<&2, Co.Rgb>} -> {pg == None{} : Maybe<&2, Co.Rgb>} -> {th.paints(TToken.get(cols, 49)) == None{} : Maybe<&2, Co.Rgb>} -> {th.tok(TPalette.parse(f), 57n) == th.builtin.val(False{}, 57n) : Maybe<&2, TFile.Val>})

law theme_parse_mode:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for +c: Co.Rgb
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  for b: {th.tok(TPalette.parse(f), 57n) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>}
  {th.light(TPalette.parse(f)) == Co.light(c) : Bool}

law theme_parse_declared:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for +c: Co.Rgb
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  ({TToken.get(cols, 57) == Some{TFile.Hex{c}} : Maybe<&2, TFile.Val>} -> {th.declared(TPalette.parse(f)) == Some{c} : Maybe<&2, Co.Rgb>}) & ({th.hexed(TToken.get(cols, 57)) == False{} : Bool} -> {th.declared(TPalette.parse(f)) == None{} : Maybe<&2, Co.Rgb>}) & {th.exports(TPalette.parse(f)) == [pg, cd, io] : List<&2, Maybe<&2, Co.Rgb>>}

law theme_light_example:
  {[TPalette.light(TFile.Th{"w", [TFile.Ent{57, TFile.Hex{Co.Rgb{255, 255, 255}}}], None{}, None{}, None{}}), TPalette.light(TFile.Th{"b", [TFile.Ent{57, TFile.Hex{Co.Rgb{0, 0, 0}}}], None{}, None{}, None{}})] == [True{}, False{}] : List<&2, Bool>}

law theme_legible_sound:
  for +xs: List<&2, Co.Rgb>
  for +pre: List<&2, TBundled.Duo>
  for +fg: Nat
  for +bg: Nat
  for +num: U32
  for +den: U32
  for +post: List<&2, TBundled.Duo>
  for at: {TBundled.pairs() == List.append(&2, TBundled.Duo, pre, TBundled.Duo{fg, bg, num, den} <> post) : List<&2, TBundled.Duo>}
  for ok: {TBundled.legible(xs) == True{} : Bool}
  {Co.contrast_ge(Ts.get(xs, fg), Ts.get(xs, bg), num, den) == True{} : Bool}

law theme_pairs_cover:
  {th.covered(59n, 0n, TBundled.pairs()) == True{} : Bool}

law theme_status_sound:
  for +xs: List<&2, Co.Rgb>
  for ok: {TBundled.status_distinct(xs) == True{} : Bool}
  {[th.apart(xs, 0n, 4n), th.apart(xs, 0n, 6n), th.apart(xs, 0n, 5n), th.apart(xs, 4n, 6n), th.apart(xs, 4n, 5n), th.apart(xs, 6n, 5n)] == [True{}, True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

law theme_ffi_answers:
  for +r: FTh.Req
  for fits: {Tw.fits(r) == True{} : Bool}
  {FTh.ffi(Tw.req(r, "")) == Tw.answer(r) : String}

law theme_ffi_left_over:
  for +r: FTh.Req
  for fits: {Tw.fits(r) == True{} : Bool}
  for c: Char
  for x: String
  {FTh.ffi(Tw.req(r, SCon{c, x})) == "E theme: malformed request" : String}

law theme_ffi_unknown_tag:
  for +k: Nat
  for +rest: String
  for big: {Nat.is_le(3n, k) == True{} : Bool}
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  {FTh.ffi(Wr.put_nat(k, rest)) == "E theme: malformed request" : String}

law theme_ffi_example:
  {[FTh.ffi("0,1,x0,1,2,zz0,1,1,30,0,0,"), FTh.ffi("1,4,dusk1,F1,4,dusk0,"), FTh.ffi("3,"), FTh.ffi("2,0,x"), FTh.ffi("100000000000000,")] == ["0,0,2,zz", "0,T1,0,0,0,0,1,2,0,", "E theme: malformed request", "E theme: malformed request", "E theme: malformed request"] : List<&2, String>}

law tui_roles_resolve:
  for f: TFile.Th
  for v: {TToken.valid(f) == True{} : Bool}
  {TC.resolves(TPalette.palette(f), TC.roles()) == True{} : Bool}

law theme_mode_background:
  for f: TFile.Th
  for g: TFile.Th
  for same: {TPalette.bg(f) == TPalette.bg(g) : Co.Rgb}
  {TPalette.light(f) == TPalette.light(g) : Bool}

law theme_palette_name_free:
  for f: TFile.Th
  for n: String
  {TPalette.palette(TPalette.rename(f, n)) == TPalette.palette(f) : List<&2, Maybe<&2, TFile.Val>>}

law theme_mode_name_free:
  for f: TFile.Th
  for n: String
  {TPalette.light(TPalette.rename(f, n)) == TPalette.light(f) : Bool}

law theme_entry_unknown:
  for +vars: List<&2, TFile.Var>
  for +k: String
  for +j: TFile.Json
  {TReader.entry(vars, TFile.REnt{k, None{}, j}) == TReader.Bad{TFile.Unknown{k}} : TReader.EntR}

law theme_entry_color:
  for +vars: List<&2, TFile.Var>
  for +k: String
  for +t: U32
  for +j: TFile.Json
  for +v: TFile.Val
  for h: {TChase.chase(vars, j) == TChase.Hit{v} : TChase.Got}
  {TReader.entry(vars, TFile.REnt{k, Some{t}, j}) == TReader.Good{TFile.Ent{t, v}} : TReader.EntR}

law theme_entry_invalid:
  for +vars: List<&2, TFile.Var>
  for +k: String
  for +t: U32
  for +j: TFile.Json
  for +why: TFile.Why
  for h: {TChase.chase(vars, j) == TChase.Miss{why} : TChase.Got}
  {TReader.entry(vars, TFile.REnt{k, Some{t}, j}) == TReader.Bad{TFile.InColor{k, why}} : TReader.EntR}

def th.own(m: Maybe<&2, TFile.Val>) -> Maybe<&2, Co.Rgb>:
  match m:
    case None{}:
      None{}
    case Some{v}:
      match v:
        case TFile.Dflt{}:
          None{}
        case TFile.Idx{i}:
          None{}
        case TFile.Hex{c}:
          Some{c}

law theme_parse_painted:
  for +f: TFile.RFile
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  for h: {TReader.read(f) == TReader.Loaded{TFile.Th{nm, cols, pg, cd, io}} : TReader.Read}
  {TPalette.parse(f) == TPalette.Painted{TPalette.vals(TPalette.palette(TFile.Th{nm, cols, pg, cd, io})), TPalette.light(TFile.Th{nm, cols, pg, cd, io}), th.own(TToken.get(cols, 57)), pg, cd, io} : TPalette.Parsed}

law theme_palette_tokens:
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  {TPalette.palette(TFile.Th{nm, cols, pg, cd, io}) == TPalette.fill.map(cols, TPalette.background(cols, pg), TToken.toks()) : List<&2, Maybe<&2, TFile.Val>>}

law theme_defaults_shipped:
  {[TPalette.defaults(False{}), TPalette.defaults(True{})] == [TBundled.table(TBundled.Forge{}), TBundled.table(TBundled.Light{})] : List<&2, List<&2, Co.Rgb>>}

law theme_light_spec:
  for +nm: String
  for +cols: List<&2, TFile.Ent>
  for +pg: Maybe<&2, Co.Rgb>
  for +cd: Maybe<&2, Co.Rgb>
  for +io: Maybe<&2, Co.Rgb>
  {TPalette.light(TFile.Th{nm, cols, pg, cd, io}) == Co.light(TPalette.background(cols, pg)) : Bool} & {TPalette.bg(TFile.Th{nm, cols, pg, cd, io}) == TPalette.background(cols, pg) : Co.Rgb}

law theme_legible_spec:
  for +xs: List<&2, Co.Rgb>
  {TBundled.legible(xs) == Ts.legible(xs) : Bool}

law theme_status_distinct_spec:
  for +xs: List<&2, Co.Rgb>
  {TBundled.status_distinct(xs) == Ts.status_distinct(xs) : Bool}
