import Base
import ./infer.bend as If

def flag(a: If.Ans, dflt: Bool) -> Bool:
  match a:
    case If.Known{v}:
      Nat.is_eq(v, 1n)
    case If.Unknown{}:
      dflt

def decide(+rs: List<&2, If.Rule>, +q: If.Query, +d: Nat, dflt: Bool) -> Bool:
  flag(If.lookup(rs, q, d), dflt)

def adaptive(compat: Maybe<&2, Bool>, a: If.Ans) -> Bool:
  match compat:
    case Some{b}:
      b
    case None{}:
      flag(a, False{})

type Lv is Data:
  Minimal{}
  Low{}
  Medium{}
  High{}

type Budgets is Data:
  Budgets{minimal: Nat, low: Nat, medium: Nat, high: Nat}

def Budgets.at(b: Budgets, l: Lv) -> Nat:
  match b:
    case Budgets{mi, lo, me, hi}:
      match l:
        case Minimal{}:
          mi
        case Low{}:
          lo
        case Medium{}:
          me
        case High{}:
          hi

def Budgets.minimal(b: Budgets) -> Nat:
  match b:
    case Budgets{mi, lo, me, hi}:
      mi

def Budgets.high(b: Budgets) -> Nat:
  match b:
    case Budgets{mi, lo, me, hi}:
      hi

def Budgets.ordered(b: Budgets) -> Bool:
  match b:
    case Budgets{+mi, +lo, +me, +hi}:
      Bool.and(Nat.is_le(mi, lo), Bool.and(Nat.is_le(lo, me), Nat.is_le(me, hi)))

type Customs is Data:
  Customs{minimal: Maybe<&2, Nat>, low: Maybe<&2, Nat>, medium: Maybe<&2, Nat>, high: Maybe<&2, Nat>}

def Customs.at(c: Customs, l: Lv) -> Maybe<&2, Nat>:
  match c:
    case Customs{mi, lo, me, hi}:
      match l:
        case Minimal{}:
          mi
        case Low{}:
          lo
        case Medium{}:
          me
        case High{}:
          hi

def Customs.none() -> Customs:
  Customs{None{}, None{}, None{}, None{}}

type ELv is Data:
  EMinimal{}
  ELow{}
  EMedium{}
  EHigh{}
  EXhigh{}
  EMax{}

def Lv.of(l: ELv) -> Lv:
  match l:
    case EMinimal{}:
      Minimal{}
    case ELow{}:
      Low{}
    case EMedium{}:
      Medium{}
    case EHigh{}:
      High{}
    case EXhigh{}:
      High{}
    case EMax{}:
      High{}

def budget(c: Customs, d: Budgets, +l: Lv) -> Nat:
  Maybe.default(&2, Nat, Customs.at(c, l), Budgets.at(d, l))

def clamp.hi(gt: Bool, x: Nat, hi: Nat) -> Nat:
  match gt:
    case True{}:
      hi
    case False{}:
      x

def clamp.lo(lt: Bool, +x: Nat, lo: Nat, +hi: Nat) -> Nat:
  match lt:
    case True{}:
      lo
    case False{}:
      clamp.hi(Nat.is_lt(hi, x), x, hi)

def clamp(+x: Nat, +lo: Nat, +hi: Nat) -> Nat:
  clamp.lo(Nat.is_lt(x, lo), x, lo, hi)

type GB is Data:
  Dynamic{}
  Tokens{n: Nat}
  Unordered{}

def gtokens(+b: Budgets, c: Customs, +l: Lv) -> Nat:
  clamp(Maybe.default(&2, Nat, Customs.at(c, l), Budgets.at(b, l)), Budgets.minimal(b), Budgets.high(b))

def gbudget.free(m: Maybe<&2, Nat>) -> GB:
  match m:
    case Some{n}:
      Tokens{n}
    case None{}:
      Dynamic{}

def gbudget.rule(ok: Bool, +b: Budgets, c: Customs, +l: Lv) -> GB:
  match ok:
    case True{}:
      Tokens{gtokens(b, c, l)}
    case False{}:
      Unordered{}

def gbudget(rule: Maybe<&2, Budgets>, c: Customs, l: Lv) -> GB:
  match rule:
    case Some{+b}:
      gbudget.rule(Budgets.ordered(b), b, c, l)
    case None{}:
      gbudget.free(Customs.at(c, l))

type Win is Data:
  Win{window: Nat, prompt: Nat, safety: Nat, floor: Nat, stops: Bool}

def cap.over(+w: Nat, +p: Nat, +s: Nat, +x: Nat) -> Bool:
  +r = Nat.sub(w, p)
  Bool.or(Bool.or(Nat.is_lt(w, p), Nat.is_lt(r, s)), Nat.is_lt(Nat.sub(r, s), x))

def cap.fit(over: Bool, +x: Nat, +w: Nat, +p: Nat, +s: Nat, +f: Nat) -> Nat:
  match over:
    case True{}:
      Nat.max(f, Nat.sub(Nat.sub(w, p), s))
    case False{}:
      x

def cap.shrink(+x: Nat, win: Win) -> Nat:
  match win:
    case Win{+w, +p, +s, +f, st}:
      cap.fit(Bool.and(Bool.not(st), Bool.and(Nat.is_lt(0n, w), cap.over(w, p, s, x))), x, w, p, s, f)

def cap.none(omit: Bool, +mm: Nat, win: Win) -> Maybe<&2, Nat>:
  match omit:
    case True{}:
      None{}
    case False{}:
      Some{cap.shrink(mm, win)}

def cap(caller: Maybe<&2, Nat>, +mm: Nat, needs: Bool, +win: Win) -> Maybe<&2, Nat>:
  match caller:
    case Some{x}:
      Some{cap.shrink(x, win)}
    case None{}:
      cap.none(Bool.not(needs), mm, win)

type Fit is Data:
  Fit{max: Nat, budget: Nat}

def Fit.max(f: Fit) -> Nat:
  match f:
    case Fit{m, b}:
      m

def Fit.budget(f: Fit) -> Nat:
  match f:
    case Fit{m, b}:
      b

def room(+b: Nat, +m: Nat, +a: Nat) -> Nat:
  Nat.min(b, Nat.sub(m, a))

def fit.cap.add(lt: Bool, +x: Nat, +mm: Nat, +b: Nat) -> Nat:
  match lt:
    case True{}:
      Nat.add(x, b)
    case False{}:
      mm

def fit.cap(base: Maybe<&2, Nat>, +mm: Nat, +b: Nat) -> Nat:
  match base:
    case None{}:
      mm
    case Some{+x}:
      fit.cap.add(Nat.is_lt(b, Nat.sub(mm, x)), x, mm, b)

def fit(base: Maybe<&2, Nat>, +mm: Nat, +b: Nat, +a: Nat, win: Win) -> Fit:
  +m = cap.shrink(fit.cap(base, mm, b), win)
  Fit{m, room(b, m, a)}

def adjust(base: Maybe<&2, Nat>, +mm: Nat, l: ELv, c: Customs, d: Budgets, +a: Nat, win: Win) -> Fit:
  fit(base, mm, budget(c, d, Lv.of(l)), a, win)

def aux_cap(+b: Nat, +a: Nat) -> Nat:
  Nat.add(b, a)

def aux_cap.add(lt: Bool, +b: Nat, +a: Nat, +top: Nat) -> Nat:
  match lt:
    case True{}:
      Nat.add(b, a)
    case False{}:
      top

def aux_cap.within(+b: Nat, +a: Nat, +top: Nat) -> Nat:
  aux_cap.add(Nat.is_lt(b, Nat.sub(top, a)), b, a, top)

def aux(c: Customs, d: Budgets, +a: Nat, +top: Nat) -> Nat:
  aux_cap.within(budget(c, d, High{}), a, top)

type EMap is Data:
  EMap{minimal: Maybe<&2, Maybe<&2, Nat>>, low: Maybe<&2, Maybe<&2, Nat>>, medium: Maybe<&2, Maybe<&2, Nat>>, high: Maybe<&2, Maybe<&2, Nat>>, xhigh: Maybe<&2, Maybe<&2, Nat>>, max: Maybe<&2, Maybe<&2, Nat>>}

def EMap.at(m: EMap, l: ELv) -> Maybe<&2, Maybe<&2, Nat>>:
  match m:
    case EMap{mi, lo, me, hi, xh, mx}:
      match l:
        case EMinimal{}:
          mi
        case ELow{}:
          lo
        case EMedium{}:
          me
        case EHigh{}:
          hi
        case EXhigh{}:
          xh
        case EMax{}:
          mx

def effort.default(l: ELv) -> Nat:
  match l:
    case EMinimal{}:
      2n
    case ELow{}:
      2n
    case EMedium{}:
      3n
    case EHigh{}:
      4n
    case EXhigh{}:
      4n
    case EMax{}:
      4n

def effort.of(e: Maybe<&2, Maybe<&2, Nat>>, +l: ELv) -> Nat:
  match e:
    case Some{w}:
      match w:
        case Some{v}:
          v
        case None{}:
          effort.default(l)
    case None{}:
      effort.default(l)

def effort(+m: EMap, +l: ELv) -> Nat:
  effort.of(EMap.at(m, l), l)

type Shape is Data:
  SClaude{}
  SGpt{}

type RFields is Data:
  RThinking{}
  RNested{e: Nat}

def gpt.default(l: ELv) -> Nat:
  match l:
    case EMinimal{}:
      2n
    case ELow{}:
      2n
    case EMedium{}:
      3n
    case EHigh{}:
      4n
    case EXhigh{}:
      5n
    case EMax{}:
      6n

def gpt.of(e: Maybe<&2, Maybe<&2, Nat>>, +l: ELv) -> Nat:
  match e:
    case Some{w}:
      match w:
        case Some{v}:
          v
        case None{}:
          gpt.default(l)
    case None{}:
      gpt.default(l)

def reasoning.at(x: Shape, e: Maybe<&2, Maybe<&2, Nat>>, +l: ELv) -> RFields:
  match x:
    case SClaude{}:
      RThinking{}
    case SGpt{}:
      RNested{gpt.of(e, l)}

def reasoning(s: Maybe<&2, Shape>, e: Maybe<&2, Maybe<&2, Nat>>, +l: ELv) -> RFields:
  match s:
    case None{}:
      RThinking{}
    case Some{x}:
      reasoning.at(x, e, l)

def budget.old(c: Customs, l: Lv) -> Nat:
  match l:
    case Minimal{}:
      Maybe.default(&2, Nat, Customs.at(c, Minimal{}), 1024n)
    case Low{}:
      Maybe.default(&2, Nat, Customs.at(c, Low{}), 2048n)
    case Medium{}:
      Maybe.default(&2, Nat, Customs.at(c, Medium{}), 8192n)
    case High{}:
      Maybe.default(&2, Nat, Customs.at(c, High{}), 16384n)

def budgets.shipped() -> Budgets:
  Budgets{1024n, 2048n, 8192n, 16384n}

type PRow is Data:
  PRow{model: Maybe<&2, Nat>, tier: Nat, mult: Nat}

def PRow.mult(r: PRow) -> Nat:
  match r:
    case PRow{m, t, k}:
      k

def same.model(want: Maybe<&2, Nat>, +m: Nat, exact: Bool) -> Bool:
  match want:
    case Some{x}:
      Bool.and(exact, Nat.is_eq(x, m))
    case None{}:
      Bool.not(exact)

def PRow.hit(r: PRow, +m: Nat, +t: Nat, exact: Bool) -> Bool:
  match r:
    case PRow{want, rt, k}:
      Bool.and(Nat.is_eq(rt, t), same.model(want, m, exact))

def price.pick(hit: Bool, +r: PRow, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{PRow.mult(r)}
    case False{}:
      later

def price.find(+rows: List<&2, PRow>, +m: Nat, +t: Nat, +exact: Bool) -> Maybe<&2, Nat>:
  match rows:
    case Nil{}:
      None{}
    case r <> rest:
      price.pick(PRow.hit(r, m, t, exact), r, price.find(rest, m, t, exact))

def price.or(first: Maybe<&2, Nat>, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match first:
    case Some{k}:
      Some{k}
    case None{}:
      later

def price(+rows: List<&2, PRow>, +m: Nat, +t: Nat) -> Maybe<&2, Nat>:
  price.or(price.find(rows, m, t, True{}), price.find(rows, m, t, False{}))

def prices.openai() -> List<&2, PRow>:
  [PRow{None{}, 1n, 50n}, PRow{None{}, 2n, 200n}, PRow{None{}, 3n, 200n}, PRow{Some{0n}, 2n, 250n}, PRow{Some{0n}, 3n, 250n}]

def prices.codex() -> List<&2, PRow>:
  [PRow{None{}, 1n, 50n}, PRow{None{}, 2n, 200n}, PRow{Some{0n}, 2n, 250n}]

def price.old.g(m: Nat) -> Nat:
  match m:
    case 0n:
      250n
    case 1n+p:
      200n

def price.old.openai(m: Nat, t: Nat) -> Nat:
  match t:
    case 0n:
      100n
    case 1n+a:
      match a:
        case 0n:
          50n
        case 1n+b:
          match b:
            case 0n:
              price.old.g(m)
            case 1n+c:
              match c:
                case 0n:
                  price.old.g(m)
                case 1n+d:
                  100n

def price.old.codex(m: Nat, t: Nat) -> Nat:
  match t:
    case 0n:
      100n
    case 1n+a:
      match a:
        case 0n:
          50n
        case 1n+b:
          match b:
            case 0n:
              price.old.g(m)
            case 1n+c:
              100n
