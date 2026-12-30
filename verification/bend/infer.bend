import Base
import ./effort.bend as Ef

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

type Lay is Data:
  Fam{}
  Mod{}
  Host{}

def Lay.rank(l: Lay) -> Nat:
  match l:
    case Fam{}:
      0n
    case Mod{}:
      1n
    case Host{}:
      2n

def Lay.eq(a: Lay, b: Lay) -> Bool:
  Nat.is_eq(Lay.rank(a), Lay.rank(b))

type Rule is Data:
  Rule{lay: Lay, target: Nat, dir: Nat, val: Nat}

def Rule.dir(r: Rule) -> Nat:
  match r:
    case Rule{l, t, d, v}:
      d

def Rule.val(r: Rule) -> Nat:
  match r:
    case Rule{l, t, d, v}:
      v

def Rule.rank(r: Rule) -> Nat:
  match r:
    case Rule{l, t, d, v}:
      Lay.rank(l)

type Query is Data:
  Query{fam: Nat, mod: Nat, host: Nat}

def applies(q: Query, r: Rule) -> Bool:
  match q:
    case Query{f, m, h}:
      match r:
        case Rule{l, t, d, v}:
          match l:
            case Fam{}:
              Nat.is_eq(t, f)
            case Mod{}:
              Nat.is_eq(t, m)
            case Host{}:
              Nat.is_eq(t, h)

def clash(a: Rule, b: Rule) -> Bool:
  match a b:
    case Rule{la, ta, da, va} Rule{lb, tb, db, vb}:
      Bool.and(Lay.eq(la, lb), Bool.and(Nat.is_eq(ta, tb), Bool.and(Nat.is_eq(da, db), Bool.not(Nat.is_eq(va, vb)))))

def clashes(+r: Rule, rs: List<&2, Rule>) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case +s <> rest:
      Bool.or(clash(r, s), clashes(r, rest))

def ambiguous(rs: List<&2, Rule>) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case +r <> +rest:
      Bool.or(clashes(r, rest), ambiguous(rest))

def known_all(rs: List<&2, Rule>, +known: List<&2, Nat>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case +r <> rest:
      Bool.and(elem(known, Rule.dir(r)), known_all(rest, known))

def compiles(+known: List<&2, Nat>, +rs: List<&2, Rule>) -> Bool:
  Bool.and(known_all(rs, known), Bool.not(ambiguous(rs)))

type Ans is Data:
  Known{val: Nat}
  Unknown{}

type Best is Data:
  Best{rank: Nat, val: Nat}

def better.at(up: Bool, x: Best, +r: Rule) -> Maybe<&2, Best>:
  match up:
    case True{}:
      Some{Best{Rule.rank(r), Rule.val(r)}}
    case False{}:
      Some{x}

def Best.rank(x: Best) -> Nat:
  match x:
    case Best{k, v}:
      k

def better(b: Maybe<&2, Best>, +r: Rule) -> Maybe<&2, Best>:
  match b:
    case None{}:
      Some{Best{Rule.rank(r), Rule.val(r)}}
    case Some{+x}:
      better.at(Nat.is_lt(Best.rank(x), Rule.rank(r)), x, r)

def use.at(+rs: List<&2, Rule>, +q: Query, +d: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case +r <> rest:
      Bool.and(applies(q, r), Nat.is_eq(Rule.dir(r), d))

def look.go(rs: List<&2, Rule>, +q: Query, +d: Nat, b: Maybe<&2, Best>, hit: Bool) -> Maybe<&2, Best>:
  match rs:
    case Nil{}:
      b
    case +r <> +rest:
      match hit:
        case True{}:
          look.go(rest, q, d, better(b, r), use.at(rest, q, d))
        case False{}:
          look.go(rest, q, d, b, use.at(rest, q, d))

def ans(b: Maybe<&2, Best>) -> Ans:
  match b:
    case None{}:
      Unknown{}
    case Some{x}:
      match x:
        case Best{k, v}:
          Known{v}

def lookup(+rs: List<&2, Rule>, +q: Query, +d: Nat) -> Ans:
  ans(look.go(rs, q, d, None{}, use.at(rs, q, d)))

def any_at(rs: List<&2, Rule>, +q: Query, +d: Nat, +k: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case +r <> rest:
      Bool.or(Bool.and(Bool.and(applies(q, r), Nat.is_eq(Rule.dir(r), d)), Nat.is_le(k, Rule.rank(r))), any_at(rest, q, d, k))

def is_known(a: Ans) -> Bool:
  match a:
    case Known{v}:
      True{}
    case Unknown{}:
      False{}

type Verdict is Data:
  Fine{}
  Unheard{}
  ClashAt{at: Nat}

def clash.head(+r: Rule, rs: List<&2, Rule>) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case s <> rest:
      clash(r, s)

def clash.go(rs: List<&2, Rule>, +r: Rule, i: Nat, hit: Bool) -> Maybe<&2, Nat>:
  match rs:
    case Nil{}:
      None{}
    case s <> +rest:
      match hit:
        case True{}:
          Some{i}
        case False{}:
          clash.go(rest, r, 1n+i, clash.head(r, rest))

def verdict(known: Bool, c: Maybe<&2, Nat>) -> Verdict:
  match known:
    case False{}:
      Unheard{}
    case True{}:
      match c:
        case None{}:
          Fine{}
        case Some{j}:
          ClashAt{j}

def verdicts.go(rs: List<&2, Rule>, +known: List<&2, Nat>, +i: Nat) -> List<&2, Verdict>:
  match rs:
    case Nil{}:
      Nil{}
    case +r <> +rest:
      verdict(elem(known, Rule.dir(r)), clash.go(rest, r, 1n+i, clash.head(r, rest))) <> verdicts.go(rest, known, 1n+i)

def verdicts(+known: List<&2, Nat>, rs: List<&2, Rule>) -> List<&2, Verdict>:
  verdicts.go(rs, known, 0n)

def Verdict.fine(v: Verdict) -> Bool:
  match v:
    case Fine{}:
      True{}
    case Unheard{}:
      False{}
    case ClashAt{j}:
      False{}

def fine_all(vs: List<&2, Verdict>) -> Bool:
  match vs:
    case Nil{}:
      True{}
    case v <> rest:
      Bool.and(Verdict.fine(v), fine_all(rest))

type Try is Data:
  Try{flag: Bool}

type Forced is Data:
  Called{}
  Missed{}

def force.next(t: Try, p: List<&2, Try> & Forced) -> List<&2, Try> & Forced:
  (ts, o) = p
  (t <> ts, o)

def force.last(c: Bool, +flag: Bool) -> List<&2, Try> & Forced:
  match c:
    case True{}:
      ([Try{flag}], Called{})
    case False{}:
      ([Try{flag}], Missed{})

def force.again(c: Bool, +flag: Bool, more: List<&2, Try> & Forced) -> List<&2, Try> & Forced:
  match c:
    case True{}:
      ([Try{flag}], Called{})
    case False{}:
      force.next(Try{flag}, more)

def force.go(replies: List<&2, Bool>, r: Nat, +flag: Bool, +sup: Bool) -> List<&2, Try> & Forced:
  match replies:
    case Nil{}:
      ([Try{flag}], Missed{})
    case c <> rest:
      match r:
        case 0n:
          force.last(c, flag)
        case 1n+q:
          force.again(c, flag, force.go(rest, q, sup, sup))

def force(r: Nat, replies: List<&2, Bool>, +sup: Bool, free: Bool) -> List<&2, Try> & Forced:
  force.go(replies, r, Bool.and(sup, free), sup)

def Try.flag(t: Try) -> Bool:
  match t:
    case Try{f}:
      f

def flags(ts: List<&2, Try>, +f: Bool) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> rest:
      Bool.and(Bool.not(Bool.xor(Try.flag(t), f)), flags(rest, f))

def called_within(n: Nat, replies: List<&2, Bool>) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+m:
      match replies:
        case Nil{}:
          False{}
        case c <> rest:
          Bool.or(c, called_within(m, rest))

def Forced.called(o: Forced) -> Bool:
  match o:
    case Called{}:
      True{}
    case Missed{}:
      False{}

type ToolPrio is Data:
  ToolPrio{id: Nat, prio: Nat}

def ToolPrio.prio(t: ToolPrio) -> Nat:
  match t:
    case ToolPrio{i, p}:
      p

type TTree is Data:
  TTip{}
  TLeaf{tool: ToolPrio}
  TNode{left: TTree, right: TTree}

type TDig is Data:
  TEnd{}
  T0{rest: TDig}
  T1{tree: TTree, rest: TDig}

def tpush(ds: TDig, t: TTree) -> TDig:
  match ds:
    case TEnd{}:
      T1{t, TEnd{}}
    case T0{rest}:
      T1{t, rest}
    case T1{t2, rest}:
      T0{tpush(rest, TNode{t2, t})}

def tbuild(ts: List<&2, ToolPrio>, ds: TDig) -> TDig:
  match ts:
    case Nil{}:
      ds
    case t <> rest:
      tbuild(rest, tpush(ds, TLeaf{t}))

def tjoin(ds: TDig, acc: TTree) -> TTree:
  match ds:
    case TEnd{}:
      acc
    case T0{rest}:
      tjoin(rest, acc)
    case T1{t, rest}:
      tjoin(rest, TNode{t, acc})

def tmerge.go(xt: List<&2, ToolPrio>, yt: List<&2, ToolPrio>, +x: ToolPrio, +y: ToolPrio, y_le_x: Bool) -> List<&2, ToolPrio>:
  match xt yt y_le_x:
    case Nil{} Nil{} True{}:
      x <> y <> Nil{}
    case Nil{} Nil{} False{}:
      y <> x <> Nil{}
    case Nil{} y2 <> yt2 True{}:
      x <> y <> y2 <> yt2
    case Nil{} +y2 <> yt2 False{}:
      y <> tmerge.go(Nil{}, yt2, x, y2, Nat.is_le(ToolPrio.prio(y2), ToolPrio.prio(x)))
    case +x2 <> xt2 Nil{} True{}:
      x <> tmerge.go(xt2, Nil{}, x2, y, Nat.is_le(ToolPrio.prio(y), ToolPrio.prio(x2)))
    case x2 <> xt2 Nil{} False{}:
      y <> x <> x2 <> xt2
    case +x2 <> xt2 y2 <> yt2 True{}:
      x <> tmerge.go(xt2, y2 <> yt2, x2, y, Nat.is_le(ToolPrio.prio(y), ToolPrio.prio(x2)))
    case x2 <> xt2 +y2 <> yt2 False{}:
      y <> tmerge.go(x2 <> xt2, yt2, x, y2, Nat.is_le(ToolPrio.prio(y2), ToolPrio.prio(x)))

def tmerge(xs: List<&2, ToolPrio>, ys: List<&2, ToolPrio>) -> List<&2, ToolPrio>:
  match xs ys:
    case Nil{} Nil{}:
      Nil{}
    case Nil{} y <> yt:
      y <> yt
    case x <> xt Nil{}:
      x <> xt
    case +x <> xt +y <> yt:
      tmerge.go(xt, yt, x, y, Nat.is_le(ToolPrio.prio(y), ToolPrio.prio(x)))

def tsort(t: TTree) -> List<&2, ToolPrio>:
  match t:
    case TTip{}:
      Nil{}
    case TLeaf{u}:
      u <> Nil{}
    case TNode{l, r}:
      tmerge(tsort(l), tsort(r))

def rank(ts: List<&2, ToolPrio>) -> List<&2, ToolPrio>:
  tsort(tjoin(tbuild(ts, TEnd{}), TTip{}))

def strict(+cap: Nat, +ts: List<&2, ToolPrio>) -> List<&2, ToolPrio> & List<&2, ToolPrio>:
  +r = rank(ts)
  (List.take(&2, ToolPrio, r, cap), List.drop(&2, ToolPrio, r, cap))

def all_ge(xs: List<&2, ToolPrio>, +p: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      Bool.and(Nat.is_le(p, ToolPrio.prio(x)), all_ge(rest, p))

def dominates(+xs: List<&2, ToolPrio>, ys: List<&2, ToolPrio>) -> Bool:
  match ys:
    case Nil{}:
      True{}
    case +y <> rest:
      Bool.and(all_ge(xs, ToolPrio.prio(y)), dominates(xs, rest))

def ToolPrio.id(t: ToolPrio) -> Nat:
  match t:
    case ToolPrio{i, p}:
      i

def tid.at(+ts: List<&2, ToolPrio>, +i: Nat) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> rest:
      Nat.is_eq(ToolPrio.id(t), i)

def count.go(ts: List<&2, ToolPrio>, +i: Nat, hit: Bool) -> Nat:
  match ts:
    case Nil{}:
      0n
    case t <> +rest:
      match hit:
        case True{}:
          1n+count.go(rest, i, tid.at(rest, i))
        case False{}:
          count.go(rest, i, tid.at(rest, i))

def count(+ts: List<&2, ToolPrio>, +i: Nat) -> Nat:
  count.go(ts, i, tid.at(ts, i))

def strict.of(cap: Maybe<&2, Nat>, +ts: List<&2, ToolPrio>) -> List<&2, ToolPrio> & List<&2, ToolPrio>:
  match cap:
    case None{}:
      (ts, Nil{})
    case Some{+c}:
      strict(c, ts)

def ids(ts: List<&2, ToolPrio>) -> List<&2, Nat>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      ToolPrio.id(t) <> ids(rest)

type Plan is Data:
  Fits{loose: List<&2, Nat>}
  Over{id: Nat}

def needs.at(ls: List<&2, ToolPrio>, +need: List<&2, Nat>) -> Bool:
  match ls:
    case Nil{}:
      False{}
    case t <> rest:
      elem(need, ToolPrio.id(t))

def needs.go(ls: List<&2, ToolPrio>, +need: List<&2, Nat>, hit: Bool) -> Maybe<&2, Nat>:
  match ls:
    case Nil{}:
      None{}
    case t <> +rest:
      match hit:
        case True{}:
          Some{ToolPrio.id(t)}
        case False{}:
          needs.go(rest, need, needs.at(rest, need))

def plan.of(m: Maybe<&2, Nat>, loose: List<&2, ToolPrio>) -> Plan:
  match m:
    case Some{i}:
      Over{i}
    case None{}:
      Fits{ids(loose)}

def plan.loose(+loose: List<&2, ToolPrio>, +need: List<&2, Nat>) -> Plan:
  plan.of(needs.go(loose, need, needs.at(loose, need)), loose)

def plan(cap: Maybe<&2, Nat>, +ts: List<&2, ToolPrio>, +need: List<&2, Nat>) -> Plan:
  plan.loose(Pair.snd(List<&2, ToolPrio>, List<&2, ToolPrio>, strict.of(cap, ts)), need)

type Cut is Data:
  Whole{}
  CutAt{at: Nat}

def quarter(+k: Nat) -> Nat:
  match k:
    case 0n:
      0n
    case 1n+a:
      match a:
        case 0n:
          0n
        case 1n+b:
          match b:
            case 0n:
              0n
            case 1n+c:
              match c:
                case 0n:
                  0n
                case 1n+d:
                  1n+quarter(d)

def periods.of(q: Nat) -> Nat:
  match q:
    case 0n:
      1n
    case 1n+r:
      1n+r

def periods(+k: Nat) -> Nat:
  periods.of(quarter(k))

def back(s: List<&2, Nat>, +i: Nat, +x: Nat) -> Bool:
  match s i:
    case Nil{} _:
      False{}
    case y <> rest 0n:
      Nat.is_eq(x, y)
    case y <> rest 1n+j:
      back(rest, j, x)

def cycle.at(s: List<&2, Nat>, +q: Nat) -> Bool:
  match s:
    case Nil{}:
      False{}
    case x <> rest:
      back(rest, q, x)

def cycle.go(s: List<&2, Nat>, +q: Nat, hit: Bool) -> Nat:
  match s:
    case Nil{}:
      0n
    case x <> +rest:
      match hit:
        case True{}:
          1n+cycle.go(rest, q, cycle.at(rest, q))
        case False{}:
          0n

def cycle(+s: List<&2, Nat>, +q: Nat) -> Nat:
  cycle.go(s, q, cycle.at(s, q))

def fires.go(+s: List<&2, Nat>, +k: Nat, +n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+q:
      Bool.or(Nat.is_le(Nat.sub(k, 1n+q), cycle(s, q)), fires.go(s, k, q))

def fires(+s: List<&2, Nat>, +k: Nat) -> Bool:
  fires.go(s, k, periods(k))

def fire.at(xs: List<&2, Nat>, +k: Nat, +seen: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      fires(x <> seen, k)

def guard.go(xs: List<&2, Nat>, +k: Nat, +seen: List<&2, Nat>, n: Nat, hit: Bool) -> Cut:
  match xs:
    case Nil{}:
      Whole{}
    case +x <> +rest:
      match hit:
        case True{}:
          CutAt{1n+n}
        case False{}:
          guard.go(rest, k, x <> seen, 1n+n, fire.at(rest, k, x <> seen))

def guard(+xs: List<&2, Nat>, +k: Nat) -> Cut:
  guard.go(xs, k, Nil{}, 0n, fire.at(xs, k, Nil{}))

def each(s: List<&2, Nat>, +q: Nat, m: Nat) -> Bool:
  match s m:
    case _ 0n:
      True{}
    case Nil{} 1n+n:
      False{}
    case x <> +rest 1n+n:
      Bool.and(back(rest, q, x), each(rest, q, n))

def periodic.go(+s: List<&2, Nat>, +k: Nat, +n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+q:
      Bool.or(each(s, q, Nat.sub(k, 1n+q)), periodic.go(s, k, q))

def periodic(+s: List<&2, Nat>, +k: Nat) -> Bool:
  periodic.go(s, k, periods(k))

def loops.go(xs: List<&2, Nat>, +k: Nat, +seen: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +x <> +rest:
      Bool.or(periodic(x <> seen, k), loops.go(rest, k, x <> seen))

def loops(+xs: List<&2, Nat>, +k: Nat) -> Bool:
  loops.go(xs, k, Nil{})

def same_run.at(+xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Nat.is_eq(y, x)

def same_run.go(xs: List<&2, Nat>, +x: Nat, hit: Bool) -> Nat:
  match xs:
    case Nil{}:
      0n
    case y <> +rest:
      match hit:
        case True{}:
          1n+same_run.go(rest, x, same_run.at(rest, x))
        case False{}:
          0n

def same_run(+xs: List<&2, Nat>, +x: Nat) -> Nat:
  same_run.go(xs, x, same_run.at(xs, x))

def repeats(xs: List<&2, Nat>, +k: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +x <> +rest:
      Bool.or(Nat.is_le(k, 1n+same_run(rest, x)), repeats(rest, k))

def Cut.cut(c: Cut) -> Bool:
  match c:
    case Whole{}:
      False{}
    case CutAt{n}:
      True{}

def reach.at(+xs: List<&2, Nat>, +t: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Nat.is_le(t, x)

def first_at.go(xs: List<&2, Nat>, +t: Nat, i: Nat, hit: Bool) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case x <> +rest:
      match hit:
        case True{}:
          Some{i}
        case False{}:
          first_at.go(rest, t, 1n+i, reach.at(rest, t))

def first_at(+xs: List<&2, Nat>, +t: Nat, i: Nat) -> Maybe<&2, Nat>:
  first_at.go(xs, t, i, reach.at(xs, t))

def steps_le(xs: List<&2, Nat>, +m: Nat, +prev: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      Bool.and(Nat.is_le(x, Nat.add(prev, m)), steps_le(rest, m, x))

def m.lt(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a:
    case None{}:
      Maybe.is_none(&2, Nat, b)
    case Some{x}:
      match b:
        case None{}:
          True{}
        case Some{y}:
          Nat.is_lt(x, y)

type Defaults is Data:
  Defaults{reasoning: List<&2, Ef.Lv>, plain: List<&2, Ef.Lv>}

def Defaults.reasoning(d: Defaults) -> List<&2, Ef.Lv>:
  match d:
    case Defaults{r, p}:
      r

def Defaults.plain(d: Defaults) -> List<&2, Ef.Lv>:
  match d:
    case Defaults{r, p}:
      p

def lad.shipped() -> Defaults:
  Defaults{[Ef.Off{}, Ef.Minimal{}, Ef.Low{}, Ef.Medium{}, Ef.High{}], [Ef.Off{}]}

def lad.chosen(explicit: Maybe<&2, Ef.LvMap>, rule: Maybe<&2, Ef.LvMap>) -> Ef.LvMap:
  match explicit:
    case Some{e}:
      e
    case None{}:
      match rule:
        case Some{r}:
          r
        case None{}:
          Ef.LvMap.none()

def lad.keep(+l: Ef.Lv, e: Ef.Ent, +dl: List<&2, Ef.Lv>) -> Bool:
  match e:
    case Ef.Missing{}:
      Ef.has(dl, l)
    case Ef.Null{}:
      False{}
    case Ef.Wire{}:
      True{}

def lad.ent(b: Bool) -> Ef.Ent:
  match b:
    case True{}:
      Ef.Wire{}
    case False{}:
      Ef.Null{}

def lad.fill.e(+l: Ef.Lv, e: Ef.Ent, +dl: List<&2, Ef.Lv>) -> Ef.Ent:
  match e:
    case Ef.Missing{}:
      lad.ent(Ef.has(dl, l))
    case Ef.Null{}:
      Ef.Null{}
    case Ef.Wire{}:
      Ef.Wire{}

def lad.fill(map: Ef.LvMap, +dl: List<&2, Ef.Lv>) -> Ef.LvMap:
  match map:
    case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
      Ef.LvMap{lad.fill.e(Ef.Off{}, o, dl), lad.fill.e(Ef.Minimal{}, mi, dl), lad.fill.e(Ef.Low{}, lo, dl), lad.fill.e(Ef.Medium{}, me, dl), lad.fill.e(Ef.High{}, hi, dl), lad.fill.e(Ef.Xhigh{}, xh, dl), lad.fill.e(Ef.Max{}, mx, dl)}

def lad.offered.of(r: Bool, map: Ef.LvMap, d: Defaults) -> List<&2, Ef.Lv>:
  match r:
    case True{}:
      Ef.offer(lad.fill(map, Defaults.reasoning(d)), Ef.ladder())
    case False{}:
      Ef.offer(lad.fill(Ef.LvMap.none(), Defaults.plain(d)), Ef.ladder())

def lad.offered(r: Bool, explicit: Maybe<&2, Ef.LvMap>, rule: Maybe<&2, Ef.LvMap>, d: Defaults) -> List<&2, Ef.Lv>:
  lad.offered.of(r, lad.chosen(explicit, rule), d)

def lad.wired.e(e: Ef.Ent) -> Bool:
  match e:
    case Ef.Missing{}:
      False{}
    case Ef.Null{}:
      False{}
    case Ef.Wire{}:
      True{}

def lad.wired(map: Ef.LvMap) -> Bool:
  match map:
    case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
      Bool.or(lad.wired.e(o), Bool.or(lad.wired.e(mi), Bool.or(lad.wired.e(lo), Bool.or(lad.wired.e(me), Bool.or(lad.wired.e(hi), Bool.or(lad.wired.e(xh), lad.wired.e(mx)))))))

def lad.wired.m(explicit: Maybe<&2, Ef.LvMap>) -> Bool:
  match explicit:
    case Some{e}:
      lad.wired(e)
    case None{}:
      False{}

def lad.reasons(flag: Bool, by_map: Bool, explicit: Maybe<&2, Ef.LvMap>) -> Bool:
  match flag:
    case True{}:
      True{}
    case False{}:
      match by_map:
        case True{}:
          lad.wired.m(explicit)
        case False{}:
          False{}

def lad.map(r: Bool, map: Ef.LvMap, d: Defaults) -> Ef.LvMap:
  match r:
    case True{}:
      lad.fill(map, Defaults.reasoning(d))
    case False{}:
      lad.fill(Ef.LvMap.none(), Defaults.plain(d))

def lad.model(r: Bool, explicit: Maybe<&2, Ef.LvMap>, rule: Maybe<&2, Ef.LvMap>, d: Defaults) -> Ef.Mdl:
  Ef.Mdl{True{}, lad.map(r, lad.chosen(explicit, rule), d)}
