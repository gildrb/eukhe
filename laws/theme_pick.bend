import Base
import ../bend/theme/choice.bend as TChoice
import ../bend/theme/name.bend as TName
import ../bend/ffi_theme.bend as FTh

law theme_resolve_first:
  for +pre: List<&2, TName.Cand>
  for +nm: String
  for +id: U32
  for +post: List<&2, TName.Cand>
  for +n: String
  for ne: {String.is_empty(n) == False{} : Bool}
  for miss: {TName.hit(pre, n) == False{} : Bool}
  for same: {String.eq(nm, n) == True{} : Bool}
  {TName.resolve.name(List.append(&2, TName.Cand, pre, TName.Cand{nm, True{}, id} <> post), n) == TName.Res{id, False{}} : TName.Res}

law theme_resolve_missing:
  for +src: List<&2, TName.Cand>
  for +n: String
  for ne: {String.is_empty(n) == False{} : Bool}
  for miss: {TName.hit(src, n) == False{} : Bool}
  {TName.resolve.name(src, n) == TName.Res{TName.dflt(), True{}} : TName.Res}

law theme_resolve_empty:
  for src: List<&2, TName.Cand>
  {TName.resolve.name(src, "") == TName.Res{TName.dflt(), False{}} : TName.Res}

def th.HitAt(src: List<&2, TName.Cand>, n: String) -> Type:
  &pre: List<&2, TName.Cand> -> &nm: String -> &id: U32 -> &post: List<&2, TName.Cand> -> ({src == List.append(&2, TName.Cand, pre, TName.Cand{nm, True{}, id} <> post) : List<&2, TName.Cand>} & {String.eq(nm, n) == True{} : Bool})

law theme_hit_found:
  for +pre: List<&2, TName.Cand>
  for +nm: String
  for +id: U32
  for +post: List<&2, TName.Cand>
  for +n: String
  for same: {String.eq(nm, n) == True{} : Bool}
  {TName.hit(List.append(&2, TName.Cand, pre, TName.Cand{nm, True{}, id} <> post), n) == True{} : Bool}

law theme_hit_witness:
  for +src: List<&2, TName.Cand>
  for +n: String
  for h: {TName.hit(src, n) == True{} : Bool}
  th.HitAt(src, n)

def th.mem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{y, rest}:
      Bool.or(Nat.is_eq(y, x), th.mem(rest, x))

def th.offers.reg(l: TChoice.Ld, +n: String) -> Bool:
  match l:
    case TChoice.Fine{nm, c}:
      match c:
        case True{}:
          False{}
        case False{}:
          String.eq(nm, n)
    case TChoice.Broke{nm, st}:
      False{}

def th.offers.custom(l: TChoice.Ld, +n: String) -> Bool:
  match l:
    case TChoice.Fine{nm, c}:
      match c:
        case True{}:
          String.eq(nm, n)
        case False{}:
          False{}
    case TChoice.Broke{nm, st}:
      False{}

def th.none.reg(ls: List<&2, TChoice.Ld>, +n: String) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{l, rest}:
      Bool.and(Bool.not(th.offers.reg(l, n)), th.none.reg(rest, n))

def th.none.custom(ls: List<&2, TChoice.Ld>, +n: String) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{l, rest}:
      Bool.and(Bool.not(th.offers.custom(l, n)), th.none.custom(rest, n))

def th.builtin.names() -> List<&2, String>:
  ["forge", "dark", "light"]

def th.index.if(hit: Bool, at: Nat, other: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{at}
    case False{}:
      other

def th.index(xs: List<&2, String>, +n: String, +at: Nat) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case Con{x, rest}:
      th.index.if(String.eq(x, n), at, th.index(rest, n, 1n+at))

def th.builtin(+n: String) -> Maybe<&2, Nat>:
  th.index.if(String.eq("eukhe", n), 0n, th.index(th.builtin.names(), n, 0n))

def th.same(m: Maybe<&2, String>, +n: String) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      String.eq(x, n)

def th.blames(l: TChoice.Ld, +n: String) -> Bool:
  match l:
    case TChoice.Fine{nm, c}:
      False{}
    case TChoice.Broke{nm, st}:
      match nm:
        case Some{x}:
          String.eq(x, n)
        case None{}:
          th.same(st, n)

def th.none.blame(ls: List<&2, TChoice.Ld>, +n: String) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{l, rest}:
      Bool.and(Bool.not(th.blames(l, n)), th.none.blame(rest, n))

def th.res(p: TChoice.Pick) -> TName.Res:
  match p:
    case TChoice.Pick{r, c, k, b}:
      r

def th.warned(p: TChoice.Pick) -> Bool:
  match p:
    case TChoice.Pick{r, c, k, b}:
      match r:
        case TName.Res{id, w}:
          w

def th.cause(p: TChoice.Pick) -> Maybe<&2, TChoice.Cause>:
  match p:
    case TChoice.Pick{r, c, k, b}:
      c

def th.clashes.of(p: TChoice.Pick) -> List<&2, TChoice.Clash>:
  match p:
    case TChoice.Pick{r, c, k, b}:
      k

def th.broken.of(p: TChoice.Pick) -> List<&2, Nat>:
  match p:
    case TChoice.Pick{r, c, k, b}:
      b

def th.when(w: Bool, c: TChoice.Cause) -> Maybe<&2, TChoice.Cause>:
  match w:
    case True{}:
      Some{c}
    case False{}:
      None{}

def th.broke.of(m: Maybe<&2, TChoice.Ld>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{l}:
      match l:
        case TChoice.Fine{nm, c}:
          False{}
        case TChoice.Broke{nm, st}:
          True{}

def th.broke.at(ls: List<&2, TChoice.Ld>, i: Nat) -> Bool:
  th.broke.of(List.get(&2, TChoice.Ld, ls, i))

def th.cause.at(m: Maybe<&2, TChoice.Cause>, +i: Nat) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{c}:
      match c:
        case TChoice.FailedAt{k}:
          Nat.is_eq(k, i)
        case TChoice.NoTheme{}:
          False{}

def th.above(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{y, rest}:
      Nat.is_lt(x, y)

def th.rising(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, +rest}:
      Bool.and(th.above(rest, x), th.rising(rest))

def th.name.of(m: Maybe<&2, TChoice.Ld>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{l}:
      match l:
        case TChoice.Fine{nm, c}:
          Some{nm}
        case TChoice.Broke{nm, st}:
          None{}

def th.name.at(ls: List<&2, TChoice.Ld>, i: Nat) -> Maybe<&2, String>:
  th.name.of(List.get(&2, TChoice.Ld, ls, i))

def th.unnamed(ls: List<&2, TChoice.Ld>, +n: String) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{l, rest}:
      match l:
        case TChoice.Fine{nm, c}:
          Bool.and(Bool.not(String.eq(nm, n)), th.unnamed(rest, n))
        case TChoice.Broke{nm, st}:
          th.unnamed(rest, n)

def th.clash.name(m: Maybe<&2, String>, +ls: List<&2, TChoice.Ld>, +i: Nat, +w: Nat) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+n}:
      Bool.and(Bool.not(Nat.is_eq(w, i)), Bool.and(th.same(th.name.at(ls, w), n), th.unnamed(List.take(&2, TChoice.Ld, ls, w), n)))

def th.clash.ok(+ls: List<&2, TChoice.Ld>, +i: Nat, +w: Nat) -> Bool:
  th.clash.name(th.name.at(ls, i), ls, i, w)

def th.clash.in(cs: List<&2, TChoice.Clash>, +i: Nat, +w: Nat) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case Con{c, rest}:
      match c:
        case TChoice.Clash{a, b}:
          Bool.or(Bool.and(Nat.is_eq(a, i), Nat.is_eq(b, w)), th.clash.in(rest, i, w))

def th.clash.above(cs: List<&2, TChoice.Clash>, +x: Nat) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case Con{c, rest}:
      match c:
        case TChoice.Clash{a, b}:
          Nat.is_lt(x, a)

def th.clash.rising(cs: List<&2, TChoice.Clash>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case Con{c, +rest}:
      match c:
        case TChoice.Clash{+a, b}:
          Bool.and(th.clash.above(rest, a), th.clash.rising(rest))

law theme_pick_registered:
  for +pre: List<&2, TChoice.Ld>
  for +nm: String
  for +post: List<&2, TChoice.Ld>
  for +n: String
  for ne: {String.is_empty(n) == False{} : Bool}
  for no: {th.none.reg(pre, n) == True{} : Bool}
  for same: {String.eq(nm, n) == True{} : Bool}
  {th.res(TChoice.pick(List.append(&2, TChoice.Ld, pre, TChoice.Fine{nm, False{}} <> post), n)) == TName.Res{U32.from_nat(Nat.add(3n, List.length(&2, TChoice.Ld, pre))), False{}} : TName.Res}

law theme_pick_builtin:
  for +ls: List<&2, TChoice.Ld>
  for +n: String
  for +k: Nat
  for no: {th.none.reg(ls, n) == True{} : Bool}
  for b: {th.builtin(n) == Some{k} : Maybe<&2, Nat>}
  {th.res(TChoice.pick(ls, n)) == TName.Res{U32.from_nat(k), False{}} : TName.Res}

law theme_pick_custom:
  for +pre: List<&2, TChoice.Ld>
  for +nm: String
  for +post: List<&2, TChoice.Ld>
  for +n: String
  for ne: {String.is_empty(n) == False{} : Bool}
  for no: {th.none.reg(List.append(&2, TChoice.Ld, pre, TChoice.Fine{nm, True{}} <> post), n) == True{} : Bool}
  for nb: {th.builtin(n) == None{} : Maybe<&2, Nat>}
  for noc: {th.none.custom(pre, n) == True{} : Bool}
  for same: {String.eq(nm, n) == True{} : Bool}
  {th.res(TChoice.pick(List.append(&2, TChoice.Ld, pre, TChoice.Fine{nm, True{}} <> post), n)) == TName.Res{U32.from_nat(Nat.add(3n, List.length(&2, TChoice.Ld, pre))), False{}} : TName.Res}

law theme_pick_default:
  for +ls: List<&2, TChoice.Ld>
  for +n: String
  ({String.is_empty(n) == True{} : Bool} -> ({th.res(TChoice.pick(ls, n)) == TName.Res{0, False{}} : TName.Res} & {th.cause(TChoice.pick(ls, n)) == None{} : Maybe<&2, TChoice.Cause>})) & ({String.is_empty(n) == False{} : Bool} -> {th.none.reg(ls, n) == True{} : Bool} -> {th.builtin(n) == None{} : Maybe<&2, Nat>} -> {th.none.custom(ls, n) == True{} : Bool} -> {th.res(TChoice.pick(ls, n)) == TName.Res{0, True{}} : TName.Res})

law theme_pick_cause_first:
  for +pre: List<&2, TChoice.Ld>
  for +x: TChoice.Ld
  for +post: List<&2, TChoice.Ld>
  for +n: String
  for no: {th.none.blame(pre, n) == True{} : Bool}
  for bl: {th.blames(x, n) == True{} : Bool}
  {th.cause(TChoice.pick(List.append(&2, TChoice.Ld, pre, x <> post), n)) == th.when(th.warned(TChoice.pick(List.append(&2, TChoice.Ld, pre, x <> post), n)), TChoice.FailedAt{List.length(&2, TChoice.Ld, pre)}) : Maybe<&2, TChoice.Cause>}

law theme_pick_cause_none:
  for +ls: List<&2, TChoice.Ld>
  for +n: String
  for no: {th.none.blame(ls, n) == True{} : Bool}
  {th.cause(TChoice.pick(ls, n)) == th.when(th.warned(TChoice.pick(ls, n)), TChoice.NoTheme{}) : Maybe<&2, TChoice.Cause>}

law theme_pick_broken_once:
  for +ls: List<&2, TChoice.Ld>
  for +n: String
  for +i: Nat
  {th.mem(th.broken.of(TChoice.pick(ls, n)), i) == Bool.and(th.broke.at(ls, i), Bool.not(th.cause.at(th.cause(TChoice.pick(ls, n)), i))) : Bool} & {th.rising(th.broken.of(TChoice.pick(ls, n))) == True{} : Bool}

law theme_pick_clashes_first:
  for +ls: List<&2, TChoice.Ld>
  for +n: String
  for +i: Nat
  for +w: Nat
  {th.clash.in(th.clashes.of(TChoice.pick(ls, n)), i, w) == th.clash.ok(ls, i, w) : Bool} & {th.clash.rising(th.clashes.of(TChoice.pick(ls, n))) == True{} : Bool}

def th.ls() -> List<&2, TChoice.Ld>:
  [TChoice.Fine{"dusk", False{}}, TChoice.Broke{Some{"mist"}, Some{"a"}}, TChoice.Broke{None{}, Some{"mist"}}, TChoice.Fine{"dusk", True{}}]

law theme_pick_example:
  {[TChoice.pick(th.ls(), "dusk"), TChoice.pick(th.ls(), "mist")] == [TChoice.Pick{TName.Res{3, False{}}, None{}, [TChoice.Clash{3n, 0n}], [1n, 2n]}, TChoice.Pick{TName.Res{0, True{}}, Some{TChoice.FailedAt{1n}}, [TChoice.Clash{3n, 0n}], [2n]}] : List<&2, TChoice.Pick>}

law theme_prefix_example:
  {TChoice.pick([], "d") == TChoice.Pick{TName.Res{0, True{}}, Some{TChoice.NoTheme{}}, [], []} : TChoice.Pick} & {FTh.ffi("1,1,d0,") == "0,T1,1,0,0,0,0," : String}

law theme_builtin_before_custom_example:
  {[TChoice.pick([TChoice.Fine{"light", True{}}], "light"), TChoice.pick([TChoice.Fine{"light", False{}}], "light")] == [TChoice.Pick{TName.Res{2, False{}}, None{}, [], []}, TChoice.Pick{TName.Res{3, False{}}, None{}, [], []}] : List<&2, TChoice.Pick>}

law theme_old_name_example:
  {[TChoice.pick([], "eukhe"), TChoice.pick([TChoice.Fine{"eukhe", True{}}], "eukhe"), TChoice.pick([TChoice.Fine{"eukhe", False{}}], "eukhe")] == [TChoice.Pick{TName.Res{0, False{}}, None{}, [], []}, TChoice.Pick{TName.Res{0, False{}}, None{}, [], []}, TChoice.Pick{TName.Res{3, False{}}, None{}, [], []}] : List<&2, TChoice.Pick>}

