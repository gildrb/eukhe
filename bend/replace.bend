import Base
import ./semver.bend as Sv

type Caller is Data:
  Interactive{}
  Background{}

type Rel is Data:
  Same{}
  Older{}
  Newer{}
  Other{}

type Verdict is Data:
  Replace{}
  Keep{rel: Rel}

type Build is Data:
  Build{rank: List<&2, Nat>, id: String}

type Start is Data:
  Start{build: Build, caller: Caller}

def Build.rank(b: Build) -> List<&2, Nat>:
  match b:
    case Build{r, i}:
      r

def zero(d: Sv.Dig) -> Bool:
  match d:
    case Sv.D0{}:
      True{}
    case Sv.D1{}:
      False{}
    case Sv.D2{}:
      False{}
    case Sv.D3{}:
      False{}
    case Sv.D4{}:
      False{}
    case Sv.D5{}:
      False{}
    case Sv.D6{}:
      False{}
    case Sv.D7{}:
      False{}
    case Sv.D8{}:
      False{}
    case Sv.D9{}:
      False{}

def top(rest: List<&2, Sv.Dig>, d: Sv.Dig) -> Sv.Dig:
  match rest:
    case Nil{}:
      d
    case r <> rr:
      top(rr, r)

def canon(ds: List<&2, Sv.Dig>) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> rest:
      match rest:
        case Nil{}:
          True{}
        case r <> rr:
          Bool.not(zero(top(rr, r)))

def fval(ds: List<&2, Sv.Dig>) -> Nat:
  match ds:
    case Nil{}:
      0n
    case d <> rest:
      Nat.add(Sv.Dig.val(d), Nat.mul(fval(rest), 10n))

def field.put(ok: Bool, ds: List<&2, Sv.Dig>) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{fval(ds)}
    case False{}:
      None{}

def field(+ds: List<&2, Sv.Dig>) -> Maybe<&2, Nat>:
  field.put(Bool.and(Nat.is_le(List.length(&2, Sv.Dig, ds), 14n), canon(ds)), ds)

def rank.of3(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>, c: Maybe<&2, Nat>, t: Nat) -> List<&2, Nat>:
  match a b c:
    case Some{x} Some{y} Some{z}:
      [x, y, t, z]
    case Some{x} Some{y} None{}:
      Nil{}
    case Some{x} None{} _:
      Nil{}
    case None{} _ _:
      Nil{}

def rank.fields(m: Maybe<&2, List<&2, List<&2, Sv.Dig>>>, t: Nat) -> List<&2, Nat>:
  match m:
    case None{}:
      Nil{}
    case Some{fs}:
      match fs:
        case Nil{}:
          Nil{}
        case c <> Nil{}:
          Nil{}
        case c <> b <> Nil{}:
          Nil{}
        case c <> b <> a <> Nil{}:
          rank.of3(field(a), field(b), field(c), t)
        case c <> b <> a <> d <> more:
          Nil{}

def core.at(dash: Bool, c: Char, rest: String) -> String:
  match dash:
    case True{}:
      SNil{}
    case False{}:
      SCon{c, rest}

def core(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, r}:
      core.at(Char.is_eq(c, '-'), c, core(r))

def tier.at(dash: Bool, rest: Nat) -> Nat:
  match dash:
    case True{}:
      0n
    case False{}:
      rest

def tier(s: String) -> Nat:
  match s:
    case SNil{}:
      1n
    case SCon{c, r}:
      tier.at(Char.is_eq(c, '-'), tier(r))

def rank.cap(short: Bool, +s: String) -> List<&2, Nat>:
  match short:
    case True{}:
      rank.fields(Sv.Ver.fields(Sv.Sym.list(core(s)), Nil{}, Nil{}), tier(s))
    case False{}:
      Nil{}

def rank(+s: String) -> List<&2, Nat>:
  rank.cap(Nat.is_le(String.length(s), 64n), s)

def Build.of(v: String, i: String) -> Build:
  Build{rank(v), i}

def lex.put(c: Cmp, t: Bool) -> Bool:
  match c:
    case LT{}:
      True{}
    case EQ{}:
      t
    case GT{}:
      False{}

def lex(x: Nat, y: Nat, t: Bool) -> Bool:
  lex.put(Nat.cmp(x, y), t)

def lt(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs ys:
    case Nil{} Nil{}:
      False{}
    case Nil{} y <> yr:
      True{}
    case x <> xr Nil{}:
      False{}
    case x <> xr y <> yr:
      lex(x, y, lt(xr, yr))

def rel.put(same: Bool, older: Bool, newer: Bool) -> Rel:
  match same:
    case True{}:
      Same{}
    case False{}:
      match older:
        case True{}:
          Older{}
        case False{}:
          match newer:
            case True{}:
              Newer{}
            case False{}:
              Other{}

def relation(c: Build, d: Build) -> Rel:
  match c d:
    case Build{+rc, ic} Build{+rd, id}:
      rel.put(String.eq(ic, id), lt(rd, rc), lt(rc, rd))

def verdict.put(r: Rel, k: Caller) -> Verdict:
  match r:
    case Same{}:
      Keep{Same{}}
    case Older{}:
      match k:
        case Interactive{}:
          Replace{}
        case Background{}:
          Keep{Older{}}
    case Newer{}:
      Keep{Newer{}}
    case Other{}:
      Keep{Other{}}

def verdict(c: Build, d: Build, k: Caller) -> Verdict:
  verdict.put(relation(c, d), k)

def after.put(v: Verdict, c: Build, d: Build) -> Build:
  match v:
    case Replace{}:
      c
    case Keep{r}:
      d

def after(s: Start, d: Maybe<&2, Build>) -> Build:
  match s:
    case Start{+c, k}:
      match d:
        case None{}:
          c
        case Some{+b}:
          after.put(verdict(c, b, k), c, b)

def replaces.put(v: Verdict) -> Nat:
  match v:
    case Replace{}:
      1n
    case Keep{r}:
      0n

def replaces(s: Start, d: Maybe<&2, Build>) -> Nat:
  match s:
    case Start{+c, k}:
      match d:
        case None{}:
          0n
        case Some{+b}:
          replaces.put(verdict(c, b, k))

def trace.go(ss: List<&2, Start>, d: Maybe<&2, Build>) -> List<&2, Build>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      +n = after(s, d)
      n <> trace.go(rest, Some{n})

def daemons(ss: List<&2, Start>) -> List<&2, Build>:
  trace.go(ss, None{})

def replaced.go(ss: List<&2, Start>, +d: Maybe<&2, Build>) -> Nat:
  match ss:
    case Nil{}:
      0n
    case +s <> rest:
      Nat.add(replaces(s, d), replaced.go(rest, Some{after(s, d)}))

def replaced(ss: List<&2, Start>) -> Nat:
  replaced.go(ss, None{})

def not_below(seen: List<&2, Build>, +b: Build) -> Bool:
  match seen:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(Bool.not(lt(Build.rank(b), Build.rank(e))), not_below(t, b))

def never_back.go(xs: List<&2, Build>, +seen: List<&2, Build>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> t:
      Bool.and(not_below(seen, x), never_back.go(t, x <> seen))

def never_back(xs: List<&2, Build>) -> Bool:
  never_back.go(xs, Nil{})

def ranks_eq(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs ys:
    case Nil{} Nil{}:
      True{}
    case Nil{} y <> yr:
      False{}
    case x <> xr Nil{}:
      False{}
    case x <> xr y <> yr:
      Bool.and(Nat.is_eq(x, y), ranks_eq(xr, yr))

def build_eq(a: Build, b: Build) -> Bool:
  match a b:
    case Build{ra, ia} Build{rb, ib}:
      Bool.and(String.eq(ia, ib), ranks_eq(ra, rb))

def has(bs: List<&2, Build>, +b: Build) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case e <> t:
      Bool.or(build_eq(e, b), has(t, b))

def covers(+bs: List<&2, Build>, ss: List<&2, Start>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case s <> rest:
      match s:
        case Start{c, k}:
          Bool.and(has(bs, c), covers(bs, rest))
