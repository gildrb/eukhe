import Base
import ../../bend/effort.bend as Ef
import ../../bend/ffi_effort.bend as FEf
import ../../bend/wire.bend as Wr

def er.lv.tag(t: Nat, s: String) -> Wr.Dec<Ef.Lv>:
  match t:
    case 0n:
      Wr.Got{Ef.Off{}, s}
    case 1n:
      Wr.Got{Ef.Minimal{}, s}
    case 2n:
      Wr.Got{Ef.Low{}, s}
    case 3n:
      Wr.Got{Ef.Medium{}, s}
    case 4n:
      Wr.Got{Ef.High{}, s}
    case 5n:
      Wr.Got{Ef.Xhigh{}, s}
    case 6n:
      Wr.Got{Ef.Max{}, s}
    case 7n+p:
      Wr.Bad{}

def er.lv.go(r: Wr.Dec<Nat>) -> Wr.Dec<Ef.Lv>:
  match r:
    case Wr.Got{t, s}:
      er.lv.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def er.lv(s: String) -> Wr.Dec<Ef.Lv>:
  er.lv.go(Wr.get_nat(s))

def er.ent.tag(t: Nat, s: String) -> Wr.Dec<Ef.Ent>:
  match t:
    case 0n:
      Wr.Got{Ef.Missing{}, s}
    case 1n:
      Wr.Got{Ef.Null{}, s}
    case 2n:
      Wr.Got{Ef.Wire{}, s}
    case 3n+p:
      Wr.Bad{}

def er.ent(r: Wr.Dec<Nat>) -> Wr.Dec<Ef.Ent>:
  match r:
    case Wr.Got{t, s}:
      er.ent.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.mx(o: Ef.Ent, mi: Ef.Ent, lo: Ef.Ent, me: Ef.Ent, hi: Ef.Ent, xh: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{mx, s}:
      Wr.Got{Ef.LvMap{o, mi, lo, me, hi, xh, mx}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.xh(o: Ef.Ent, mi: Ef.Ent, lo: Ef.Ent, me: Ef.Ent, hi: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{xh, s}:
      er.map.mx(o, mi, lo, me, hi, xh, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.hi(o: Ef.Ent, mi: Ef.Ent, lo: Ef.Ent, me: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{hi, s}:
      er.map.xh(o, mi, lo, me, hi, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.me(o: Ef.Ent, mi: Ef.Ent, lo: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{me, s}:
      er.map.hi(o, mi, lo, me, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.lo(o: Ef.Ent, mi: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{lo, s}:
      er.map.me(o, mi, lo, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.mi(o: Ef.Ent, r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{mi, s}:
      er.map.lo(o, mi, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map.o(r: Wr.Dec<Ef.Ent>) -> Wr.Dec<Ef.LvMap>:
  match r:
    case Wr.Got{o, s}:
      er.map.mi(o, er.ent(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.map(s: String) -> Wr.Dec<Ef.LvMap>:
  er.map.o(er.ent(Wr.get_nat(s)))

def er.mmap.some(r: Wr.Dec<Ef.LvMap>) -> Wr.Dec<Maybe<&2, Ef.LvMap>>:
  match r:
    case Wr.Got{m, s}:
      Wr.Got{Some{m}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.mmap.tag(t: Nat, s: String) -> Wr.Dec<Maybe<&2, Ef.LvMap>>:
  match t:
    case 0n:
      Wr.Got{None{}, s}
    case 1n:
      er.mmap.some(er.map(s))
    case 2n+p:
      Wr.Bad{}

def er.mmap(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Ef.LvMap>>:
  match r:
    case Wr.Got{t, s}:
      er.mmap.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def er.dir.tag(t: Nat, s: String) -> Wr.Dec<Ef.Dir>:
  match t:
    case 0n:
      Wr.Got{Ef.Forward{}, s}
    case 1n:
      Wr.Got{Ef.Backward{}, s}
    case 2n+p:
      Wr.Bad{}

def er.dir(r: Wr.Dec<Nat>) -> Wr.Dec<Ef.Dir>:
  match r:
    case Wr.Got{t, s}:
      er.dir.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def er.lvs(s: String) -> Wr.Dec<List<&2, Ef.Lv>>:
  Wr.get_list(~Ef.Lv, ~er.lv, s)

def er.facts.pl(f: Bool, bm: Bool, ex: Maybe<&2, Ef.LvMap>, ru: Maybe<&2, Ef.LvMap>, re: List<&2, Ef.Lv>, r: Wr.Dec<List<&2, Ef.Lv>>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{pl, s}:
      Wr.Got{FEf.Facts{f, bm, ex, ru, re, pl}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts.re(f: Bool, bm: Bool, ex: Maybe<&2, Ef.LvMap>, ru: Maybe<&2, Ef.LvMap>, r: Wr.Dec<List<&2, Ef.Lv>>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{re, s}:
      er.facts.pl(f, bm, ex, ru, re, er.lvs(s))
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts.ru(f: Bool, bm: Bool, ex: Maybe<&2, Ef.LvMap>, r: Wr.Dec<Maybe<&2, Ef.LvMap>>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{ru, s}:
      er.facts.re(f, bm, ex, ru, er.lvs(s))
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts.ex(f: Bool, bm: Bool, r: Wr.Dec<Maybe<&2, Ef.LvMap>>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{ex, s}:
      er.facts.ru(f, bm, ex, er.mmap(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts.bm(f: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{bm, s}:
      er.facts.ex(f, bm, er.mmap(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts.f(r: Wr.Dec<Bool>) -> Wr.Dec<FEf.Facts>:
  match r:
    case Wr.Got{f, s}:
      er.facts.bm(f, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def er.facts(s: String) -> Wr.Dec<FEf.Facts>:
  er.facts.f(Wr.get_bool(s))

def er.offered(r: Wr.Dec<FEf.Facts>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{f, s}:
      Wr.Got{FEf.Offered{f}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.clamp.l(f: FEf.Facts, r: Wr.Dec<Ef.Lv>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{l, s}:
      Wr.Got{FEf.Clamp{f, l}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.clamp(r: Wr.Dec<FEf.Facts>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{f, s}:
      er.clamp.l(f, er.lv(s))
    case Wr.Bad{}:
      Wr.Bad{}

def er.cycle.d(f: FEf.Facts, l: Ef.Lv, r: Wr.Dec<Ef.Dir>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{d, s}:
      Wr.Got{FEf.Cycle{f, l, d}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def er.cycle.l(f: FEf.Facts, r: Wr.Dec<Ef.Lv>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{l, s}:
      er.cycle.d(f, l, er.dir(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def er.cycle(r: Wr.Dec<FEf.Facts>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{f, s}:
      er.cycle.l(f, er.lv(s))
    case Wr.Bad{}:
      Wr.Bad{}

def er.req.tag(t: Nat, s: String) -> Wr.Dec<FEf.Req>:
  match t:
    case 0n:
      er.offered(er.facts(s))
    case 1n:
      er.clamp(er.facts(s))
    case 2n:
      er.cycle(er.facts(s))
    case 3n+p:
      Wr.Bad{}

def er.req(r: Wr.Dec<Nat>) -> Wr.Dec<FEf.Req>:
  match r:
    case Wr.Got{t, s}:
      er.req.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def er.read(s: String) -> Wr.Dec<FEf.Req>:
  er.req(Wr.get_nat(s))

def es.if(-A: Data, b: Bool, t: A, e: A) -> A:
  match b:
    case True{}:
      t
    case False{}:
      e

def es.idx(l: Ef.Lv) -> Nat:
  match l:
    case Ef.Off{}:
      0n
    case Ef.Minimal{}:
      1n
    case Ef.Low{}:
      2n
    case Ef.Medium{}:
      3n
    case Ef.High{}:
      4n
    case Ef.Xhigh{}:
      5n
    case Ef.Max{}:
      6n

def es.same(a: Ef.Lv, b: Ef.Lv) -> Bool:
  Nat.is_eq(es.idx(a), es.idx(b))

def es.has(xs: List<&2, Ef.Lv>, +l: Ef.Lv) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(es.same(x, l), es.has(rest, l))

def es.ladder() -> List<&2, Ef.Lv>:
  [Ef.Off{}, Ef.Minimal{}, Ef.Low{}, Ef.Medium{}, Ef.High{}, Ef.Xhigh{}, Ef.Max{}]

def es.entry(l: Ef.Lv, m: Ef.LvMap) -> Ef.Ent:
  match l:
    case Ef.Off{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          o
    case Ef.Minimal{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          mi
    case Ef.Low{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          lo
    case Ef.Medium{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          me
    case Ef.High{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          hi
    case Ef.Xhigh{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          xh
    case Ef.Max{}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          mx

def es.wire(e: Ef.Ent) -> Bool:
  match e:
    case Ef.Missing{}:
      False{}
    case Ef.Null{}:
      False{}
    case Ef.Wire{}:
      True{}

def es.wired(explicit: Maybe<&2, Ef.LvMap>) -> Bool:
  match explicit:
    case None{}:
      False{}
    case Some{m}:
      match m:
        case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
          Bool.or(es.wire(o), Bool.or(es.wire(mi), Bool.or(es.wire(lo), Bool.or(es.wire(me), Bool.or(es.wire(hi), Bool.or(es.wire(xh), es.wire(mx)))))))

def es.reasons(flag: Bool, bm: Bool, explicit: Maybe<&2, Ef.LvMap>) -> Bool:
  Bool.or(flag, Bool.and(bm, es.wired(explicit)))

def es.chosen(explicit: Maybe<&2, Ef.LvMap>, rule: Maybe<&2, Ef.LvMap>) -> Ef.LvMap:
  match explicit:
    case Some{e}:
      e
    case None{}:
      match rule:
        case Some{r}:
          r
        case None{}:
          Ef.LvMap{Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}}

def es.keep.e(e: Ef.Ent, rs: List<&2, Ef.Lv>, +l: Ef.Lv) -> Bool:
  match e:
    case Ef.Missing{}:
      es.has(rs, l)
    case Ef.Null{}:
      False{}
    case Ef.Wire{}:
      True{}

def es.keep(r: Bool, ch: Ef.LvMap, rs: List<&2, Ef.Lv>, pl: List<&2, Ef.Lv>, +l: Ef.Lv) -> Bool:
  match r:
    case True{}:
      es.keep.e(es.entry(l, ch), rs, l)
    case False{}:
      es.has(pl, l)

def es.offer(xs: List<&2, Ef.Lv>, +r: Bool, +ch: Ef.LvMap, +rs: List<&2, Ef.Lv>, +pl: List<&2, Ef.Lv>) -> List<&2, Ef.Lv>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> +rest:
      es.if(List<&2, Ef.Lv>, es.keep(r, ch, rs, pl, x), x <> es.offer(rest, r, ch, rs, pl), es.offer(rest, r, ch, rs, pl))

def es.offered(f: FEf.Facts) -> List<&2, Ef.Lv>:
  match f:
    case FEf.Facts{flag, bm, +ex, ru, rs, pl}:
      es.offer(es.ladder(), es.reasons(flag, bm, ex), es.chosen(ex, ru), rs, pl)

def es.pick(+lad: List<&2, Ef.Lv>, xs: List<&2, Ef.Lv>) -> Maybe<&2, Ef.Lv>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      es.if(Maybe<&2, Ef.Lv>, es.has(lad, x), Some{x}, es.pick(lad, rest))

def es.others(l: Ef.Lv) -> List<&2, Ef.Lv>:
  match l:
    case Ef.Off{}:
      [Ef.Minimal{}, Ef.Low{}, Ef.Medium{}, Ef.High{}, Ef.Xhigh{}, Ef.Max{}]
    case Ef.Minimal{}:
      [Ef.Low{}, Ef.Medium{}, Ef.High{}, Ef.Xhigh{}, Ef.Max{}, Ef.Off{}]
    case Ef.Low{}:
      [Ef.Medium{}, Ef.High{}, Ef.Xhigh{}, Ef.Max{}, Ef.Minimal{}, Ef.Off{}]
    case Ef.Medium{}:
      [Ef.High{}, Ef.Xhigh{}, Ef.Max{}, Ef.Low{}, Ef.Minimal{}, Ef.Off{}]
    case Ef.High{}:
      [Ef.Xhigh{}, Ef.Max{}, Ef.Medium{}, Ef.Low{}, Ef.Minimal{}, Ef.Off{}]
    case Ef.Xhigh{}:
      [Ef.Max{}, Ef.High{}, Ef.Medium{}, Ef.Low{}, Ef.Minimal{}, Ef.Off{}]
    case Ef.Max{}:
      [Ef.Xhigh{}, Ef.High{}, Ef.Medium{}, Ef.Low{}, Ef.Minimal{}, Ef.Off{}]

def es.first(xs: List<&2, Ef.Lv>, d: Ef.Lv) -> Ef.Lv:
  match xs:
    case Nil{}:
      d
    case x <> rest:
      x

def es.last(xs: List<&2, Ef.Lv>, d: Ef.Lv) -> Ef.Lv:
  match xs:
    case Nil{}:
      d
    case x <> rest:
      es.last(rest, x)

def es.or(m: Maybe<&2, Ef.Lv>, d: Ef.Lv) -> Ef.Lv:
  match m:
    case Some{x}:
      x
    case None{}:
      d

def es.clamp(+lad: List<&2, Ef.Lv>, +l: Ef.Lv) -> Ef.Lv:
  es.if(Ef.Lv, es.has(lad, l), l, es.or(es.pick(lad, es.others(l)), es.first(lad, Ef.Off{})))

def es.two(xs: List<&2, Ef.Lv>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      match rest:
        case Nil{}:
          False{}
        case y <> more:
          True{}

def es.after(xs: List<&2, Ef.Lv>, +c: Ef.Lv, +top: Ef.Lv) -> Maybe<&2, Ef.Lv>:
  match xs:
    case Nil{}:
      None{}
    case x <> +rest:
      es.if(Maybe<&2, Ef.Lv>, es.same(x, c), Some{es.first(rest, top)}, es.after(rest, c, top))

def es.before(xs: List<&2, Ef.Lv>, +c: Ef.Lv, prev: Ef.Lv) -> Maybe<&2, Ef.Lv>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      es.if(Maybe<&2, Ef.Lv>, es.same(x, c), Some{prev}, es.before(rest, c, x))

def es.step(d: Ef.Dir, +lad: List<&2, Ef.Lv>, +c: Ef.Lv) -> Maybe<&2, Ef.Lv>:
  match d:
    case Ef.Forward{}:
      es.after(lad, c, es.first(lad, Ef.Off{}))
    case Ef.Backward{}:
      es.before(lad, c, es.last(lad, Ef.Off{}))

def es.cycle(+lad: List<&2, Ef.Lv>, +l: Ef.Lv, d: Ef.Dir) -> Maybe<&2, Ef.Lv>:
  es.if(Maybe<&2, Ef.Lv>, es.two(lad), es.step(d, lad, es.clamp(lad, l)), None{})

def es.lv(l: Ef.Lv, rest: String) -> String:
  Wr.put_nat(es.idx(l), rest)

def es.mlv(m: Maybe<&2, Ef.Lv>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{l}:
      Wr.put_nat(1n, es.lv(l, rest))

def es.reply(q: FEf.Req) -> String:
  match q:
    case FEf.Offered{f}:
      Wr.put_list(~Ef.Lv, ~es.lv, es.offered(f), "")
    case FEf.Clamp{f, l}:
      es.lv(es.clamp(es.offered(f), l), "")
    case FEf.Cycle{f, l, d}:
      es.mlv(es.cycle(es.offered(f), l, d), "")

def es.end(whole: Bool, q: FEf.Req) -> String:
  match whole:
    case True{}:
      es.reply(q)
    case False{}:
      Wr.err("ladder request: input left over")

def es.run(r: Wr.Dec<FEf.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      es.end(Wr.end(s), q)
    case Wr.Bad{}:
      Wr.err("ladder request: malformed")

def es.spec(s: String) -> String:
  es.run(er.read(s))

law core_effort_ffi_exact:
  for +s: String
  {FEf.ffi(s) == es.spec(s) : String}
