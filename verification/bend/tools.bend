import Base

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

type Ev is Data:
  Join{t: Nat}
  Quit{t: Nat}
  Turn{}

type Sess is Data:
  Sess{roster: List<&2, Nat>, dyn: List<&2, Nat>, sent: List<&2, List<&2, Nat>>}

def Sess.roster(s: Sess) -> List<&2, Nat>:
  match s:
    case Sess{r, d, x}:
      r

def Sess.dyn(s: Sess) -> List<&2, Nat>:
  match s:
    case Sess{r, d, x}:
      d

def Sess.sent(s: Sess) -> List<&2, List<&2, Nat>>:
  match s:
    case Sess{r, d, x}:
      x

def is.at(+xs: List<&2, Nat>, +t: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Nat.is_eq(y, t)

def drop.go(xs: List<&2, Nat>, +t: Nat, hit: Bool) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case y <> +rest:
      match hit:
        case True{}:
          drop.go(rest, t, is.at(rest, t))
        case False{}:
          y <> drop.go(rest, t, is.at(rest, t))

def drop(+xs: List<&2, Nat>, +t: Nat) -> List<&2, Nat>:
  drop.go(xs, t, is.at(xs, t))

def step(s: Sess, e: Ev) -> Sess:
  match s:
    case Sess{+r, d, x}:
      match e:
        case Join{t}:
          Sess{r, t <> d, x}
        case Quit{t}:
          Sess{r, drop(d, t), x}
        case Turn{}:
          Sess{r, d, r <> x}

def run(es: List<&2, Ev>, s: Sess) -> Sess:
  match es:
    case Nil{}:
      s
    case e <> rest:
      run(rest, step(s, e))

def ids.eq(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      match ys:
        case Nil{}:
          True{}
        case y <> yr:
          False{}
    case x <> xr:
      match ys:
        case Nil{}:
          False{}
        case y <> yr:
          Bool.and(Nat.is_eq(x, y), ids.eq(xr, yr))

def all_eq(xs: List<&2, List<&2, Nat>>, +r: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(ids.eq(x, r), all_eq(rest, r))

def dyn_call(+s: Sess, +t: Nat) -> Bool:
  elem(Sess.dyn(s), t)

type Schema is Data:
  Schema{params: List<&2, Nat>, version: Nat}

def intent() -> Nat:
  0n

def add_intent(has: Bool, +ps: List<&2, Nat>) -> List<&2, Nat>:
  match has:
    case True{}:
      ps
    case False{}:
      intent() <> ps

def build(s: Schema) -> Schema:
  match s:
    case Schema{+ps, v}:
      Schema{add_intent(elem(ps, intent()), ps), Nat.max(v, 1n)}

def Schema.params(s: Schema) -> List<&2, Nat>:
  match s:
    case Schema{p, v}:
      p

def Schema.version(s: Schema) -> Nat:
  match s:
    case Schema{p, v}:
      v

type Seg is Data:
  Name{n: Nat}
  Up{}
  Here{}

def walk(segs: List<&2, Seg>, at: List<&2, Nat>) -> Maybe<&2, List<&2, Nat>>:
  match segs:
    case Nil{}:
      Some{at}
    case s <> rest:
      match s:
        case Name{n}:
          walk(rest, n <> at)
        case Here{}:
          walk(rest, at)
        case Up{}:
          match at:
            case Nil{}:
              None{}
            case a <> above:
              walk(rest, above)

def resolve(segs: List<&2, Seg>) -> Maybe<&2, List<&2, Nat>>:
  walk(segs, Nil{})

def stays(segs: List<&2, Seg>, d: Nat) -> Bool:
  match segs:
    case Nil{}:
      True{}
    case s <> rest:
      match s:
        case Name{n}:
          stays(rest, 1n+d)
        case Here{}:
          stays(rest, d)
        case Up{}:
          match d:
            case 0n:
              False{}
            case 1n+e:
              stays(rest, e)

type Step is Data:
  Step{id: Nat, effs: List<&2, Nat>}

def join(ps: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      List.append(&2, Nat, p, join(rest))

type Part is Data:
  Part{own: List<&2, Nat>, secret: Bool}

def plain.add(drop: Bool, c: Nat, acc: List<&2, Nat>) -> List<&2, Nat>:
  match drop:
    case True{}:
      acc
    case False{}:
      c <> acc

def plain(cs: List<&2, Nat>) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case +c <> rest:
      plain.add(Nat.is_eq(c, 6n), c, plain(rest))

def part.effs(p: Part) -> List<&2, Nat>:
  match p:
    case Part{o, s}:
      match s:
        case True{}:
          6n <> plain(o)
        case False{}:
          plain(o)

def parts.effs(ps: List<&2, Part>) -> List<&2, List<&2, Nat>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      part.effs(p) <> parts.effs(rest)

type Piece is Data:
  Piece{own: List<&2, Nat>, secret: Bool, mine: Bool}

def piece.effs(p: Piece) -> List<&2, Nat>:
  match p:
    case Piece{o, s, m}:
      part.effs(Part{o, s})

def pieces.effs(ps: List<&2, Piece>) -> List<&2, Nat>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      List.append(&2, Nat, piece.effs(p), pieces.effs(rest))

def pieces.mine(ps: List<&2, Piece>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      match p:
        case Piece{o, s, m}:
          Bool.or(m, pieces.mine(rest))

type Verdict is Data:
  Runs{}
  Refused{}

def verdict.of(mine: Bool) -> Verdict:
  match mine:
    case True{}:
      Refused{}
    case False{}:
      Runs{}

def verdict(ps: List<&2, Piece>) -> Verdict:
  verdict.of(pieces.mine(ps))

type Planned is Data:
  Planned{id: Nat, effs: List<&2, Nat>, mine: Bool}

def plan(i: Nat, +ps: List<&2, Piece>) -> Planned:
  Planned{i, pieces.effs(ps), pieces.mine(ps)}

type Halt is Data:
  AllRan{}
  StoppedAt{at: Nat}

type Did is Data:
  Did{ran: List<&2, Step>, end: Halt}

def did.add(s: Step, d: Did) -> Did:
  match d:
    case Did{ss, e}:
      Did{s <> ss, e}

def script(ss: List<&2, Planned>) -> Did:
  match ss:
    case Nil{}:
      Did{Nil{}, AllRan{}}
    case s <> rest:
      match s:
        case Planned{i, e, m}:
          match m:
            case True{}:
              Did{Nil{}, StoppedAt{i}}
            case False{}:
              did.add(Step{i, e}, script(rest))
