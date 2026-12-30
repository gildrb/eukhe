import Base

type Lv is Data:
  Off{}
  Minimal{}
  Low{}
  Medium{}
  High{}
  Xhigh{}
  Max{}

def Lv.idx(l: Lv) -> Nat:
  match l:
    case Off{}:
      0n
    case Minimal{}:
      1n
    case Low{}:
      2n
    case Medium{}:
      3n
    case High{}:
      4n
    case Xhigh{}:
      5n
    case Max{}:
      6n

def Lv.eq(a: Lv, b: Lv) -> Bool:
  Nat.is_eq(Lv.idx(a), Lv.idx(b))

def ladder() -> List<&2, Lv>:
  [Off{}, Minimal{}, Low{}, Medium{}, High{}, Xhigh{}, Max{}]

def ext(l: Lv) -> Bool:
  match l:
    case Off{}:
      False{}
    case Minimal{}:
      False{}
    case Low{}:
      False{}
    case Medium{}:
      False{}
    case High{}:
      False{}
    case Xhigh{}:
      True{}
    case Max{}:
      True{}

type Ent is Data:
  Missing{}
  Null{}
  Wire{}

type LvMap is Data:
  LvMap{off: Ent, minimal: Ent, low: Ent, medium: Ent, high: Ent, xhigh: Ent, max: Ent}

def LvMap.none() -> LvMap:
  LvMap{Missing{}, Missing{}, Missing{}, Missing{}, Missing{}, Missing{}, Missing{}}

def entry(l: Lv, map: LvMap) -> Ent:
  match l:
    case Off{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          o
    case Minimal{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          mi
    case Low{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          lo
    case Medium{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          me
    case High{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          hi
    case Xhigh{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          xh
    case Max{}:
      match map:
        case LvMap{o, mi, lo, me, hi, xh, mx}:
          mx

type Mdl is Data:
  Mdl{reasoning: Bool, map: LvMap}

def keep.e(l: Lv, e: Ent) -> Bool:
  match e:
    case Missing{}:
      Bool.not(ext(l))
    case Null{}:
      False{}
    case Wire{}:
      True{}

def keep(+map: LvMap, +l: Lv) -> Bool:
  keep.e(l, entry(l, map))

def cons_if(b: Bool, x: Lv, xs: List<&2, Lv>) -> List<&2, Lv>:
  match b:
    case True{}:
      x <> xs
    case False{}:
      xs

def offer(+map: LvMap, xs: List<&2, Lv>) -> List<&2, Lv>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      cons_if(keep(map, x), x, offer(map, rest))

def offered(m: Mdl) -> List<&2, Lv>:
  match m:
    case Mdl{reasoning, map}:
      match reasoning:
        case True{}:
          offer(map, ladder())
        case False{}:
          [Off{}]

def has(xs: List<&2, Lv>, +l: Lv) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Lv.eq(x, l), has(rest, l))

def empty(xs: List<&2, Lv>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      False{}

def above(+k: Nat, xs: List<&2, Lv>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(Nat.is_lt(k, Lv.idx(x)), above(k, rest))

def asc(xs: List<&2, Lv>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> +rest:
      Bool.and(above(Lv.idx(x), rest), asc(rest))

def first(xs: List<&2, Lv>, d: Lv) -> Lv:
  match xs:
    case Nil{}:
      d
    case x <> rest:
      x

def scan(+l: Lv) -> List<&2, Lv>:
  List.append(&2, Lv, List.drop(&2, Lv, ladder(), Lv.idx(l)), List.reverse(&2, Lv, List.take(&2, Lv, ladder(), Lv.idx(l))))

def in.at(xs: List<&2, Lv>, +lad: List<&2, Lv>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      has(lad, x)

def find.go(xs: List<&2, Lv>, +lad: List<&2, Lv>, d: Lv, hit: Bool) -> Lv:
  match xs:
    case Nil{}:
      d
    case +x <> +rest:
      match hit:
        case True{}:
          x
        case False{}:
          find.go(rest, lad, d, in.at(rest, lad))

def clamp.at(b: Bool, +l: Lv, +lad: List<&2, Lv>) -> Lv:
  match b:
    case True{}:
      l
    case False{}:
      find.go(scan(l), lad, first(lad, Off{}), in.at(scan(l), lad))

def clamp.in(+lad: List<&2, Lv>, +l: Lv) -> Lv:
  clamp.at(has(lad, l), l, lad)

def clamp(+m: Mdl, +l: Lv) -> Lv:
  clamp.in(offered(m), l)

type Dir is Data:
  Forward{}
  Backward{}

def two(xs: List<&2, Lv>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      match rest:
        case Nil{}:
          False{}
        case y <> more:
          True{}

def last(xs: List<&2, Lv>, d: Lv) -> Lv:
  match xs:
    case Nil{}:
      d
    case x <> rest:
      last(rest, x)

def at(xs: List<&2, Lv>, +c: Lv) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Lv.eq(x, c)

def fwd.go(xs: List<&2, Lv>, +c: Lv, top: Lv, hit: Bool) -> Maybe<&2, Lv>:
  match xs:
    case Nil{}:
      None{}
    case x <> +rest:
      match hit:
        case True{}:
          Some{first(rest, top)}
        case False{}:
          fwd.go(rest, c, top, at(rest, c))

def bwd.go(xs: List<&2, Lv>, +c: Lv, prev: Lv, hit: Bool) -> Maybe<&2, Lv>:
  match xs:
    case Nil{}:
      None{}
    case +x <> +rest:
      match hit:
        case True{}:
          Some{prev}
        case False{}:
          bwd.go(rest, c, x, at(rest, c))

def move(d: Dir, +lad: List<&2, Lv>, +c: Lv) -> Maybe<&2, Lv>:
  match d:
    case Forward{}:
      fwd.go(lad, c, first(lad, Off{}), at(lad, c))
    case Backward{}:
      bwd.go(lad, c, last(lad, Off{}), at(lad, c))

def cycle.at(b: Bool, +lad: List<&2, Lv>, +l: Lv, d: Dir) -> Maybe<&2, Lv>:
  match b:
    case True{}:
      move(d, lad, clamp.in(lad, l))
    case False{}:
      None{}

def cycle.in(+lad: List<&2, Lv>, +l: Lv, d: Dir) -> Maybe<&2, Lv>:
  cycle.at(two(lad), lad, l, d)

def cycle(+m: Mdl, +l: Lv, d: Dir) -> Maybe<&2, Lv>:
  cycle.in(offered(m), l, d)

def turn(+m: Mdl, +l: Lv, d: Dir) -> Lv:
  Maybe.default(&2, Lv, cycle(m, l, d), l)

type Sess is Data:
  Sess{model: Maybe<&2, Mdl>, stored: Maybe<&2, Lv>}

type Act is Data:
  Switch{m: Mdl}
  SetLevel{l: Lv}
  Step{d: Dir}

type Shown is Data:
  Default{}
  Level{l: Lv}

def Sess.stored(s: Sess) -> Maybe<&2, Lv>:
  match s:
    case Sess{mo, st}:
      st

def fit(mo: Maybe<&2, Mdl>, +l: Lv) -> Lv:
  match mo:
    case None{}:
      l
    case Some{m}:
      clamp(m, l)

def open(s: Sess, dflt: Lv) -> Sess:
  match s:
    case Sess{+mo, st}:
      Sess{mo, Some{fit(mo, Maybe.default(&2, Lv, st, dflt))}}

def step.set(+m: Mdl, r: Maybe<&2, Lv>, l: Lv) -> Lv:
  match r:
    case None{}:
      l
    case Some{k}:
      clamp(m, k)

def step.lv(mo: Maybe<&2, Mdl>, +l: Lv, d: Dir) -> Lv:
  match mo:
    case None{}:
      l
    case Some{+m}:
      step.set(m, cycle(m, l, d), l)

def act.set(a: Act, +mo: Maybe<&2, Mdl>, +l: Lv) -> Sess:
  match a:
    case Switch{+m}:
      Sess{Some{m}, Some{clamp(m, l)}}
    case SetLevel{k}:
      Sess{mo, Some{fit(mo, k)}}
    case Step{d}:
      Sess{mo, Some{step.lv(mo, l, d)}}

def act.unset(a: Act, +mo: Maybe<&2, Mdl>) -> Sess:
  match a:
    case Switch{m}:
      Sess{Some{m}, None{}}
    case SetLevel{k}:
      Sess{mo, Some{fit(mo, k)}}
    case Step{d}:
      Sess{mo, None{}}

def act(a: Act, s: Sess) -> Sess:
  match s:
    case Sess{mo, st}:
      match st:
        case None{}:
          act.unset(a, mo)
        case Some{l}:
          act.set(a, mo, l)

def run(acts: List<&2, Act>, s: Sess) -> Sess:
  match acts:
    case Nil{}:
      s
    case a <> rest:
      run(rest, act(a, s))

def sent(s: Sess) -> Lv:
  match s:
    case Sess{mo, st}:
      fit(mo, Maybe.default(&2, Lv, st, Off{}))

def shown(s: Sess) -> Shown:
  match s:
    case Sess{mo, st}:
      match st:
        case None{}:
          Default{}
        case Some{l}:
          Level{fit(mo, l)}
