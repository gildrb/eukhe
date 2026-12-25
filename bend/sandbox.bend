import Base

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

type Frame is Data:
  Frame{id: Nat, len: Nat, kind: Nat}

def Frame.id(f: Frame) -> Nat:
  match f:
    case Frame{i, l, k}:
      i

type Reply is Data:
  Ok{id: Nat}
  Err{id: Nat}

def Reply.id(r: Reply) -> Nat:
  match r:
    case Ok{i}:
      i
    case Err{i}:
      i

def accepts(+max: Nat, +allowed: List<&2, Nat>, f: Frame) -> Bool:
  match f:
    case Frame{i, l, k}:
      Bool.and(Nat.is_le(l, max), elem(allowed, k))

type Host is Data:
  Host{replies: List<&2, Reply>, ran: List<&2, Frame>}

def Host.replies(h: Host) -> List<&2, Reply>:
  match h:
    case Host{r, x}:
      r

def Host.ran(h: Host) -> List<&2, Frame>:
  match h:
    case Host{r, x}:
      x

def host.add(good: Bool, +f: Frame, h: Host) -> Host:
  match good:
    case True{}:
      match h:
        case Host{rs, xs}:
          Host{Ok{Frame.id(f)} <> rs, f <> xs}
    case False{}:
      match h:
        case Host{rs, xs}:
          Host{Err{Frame.id(f)} <> rs, xs}

def serve(fs: List<&2, Frame>, +max: Nat, +allowed: List<&2, Nat>) -> Host:
  match fs:
    case Nil{}:
      Host{Nil{}, Nil{}}
    case +f <> rest:
      host.add(accepts(max, allowed, f), f, serve(rest, max, allowed))

def reply.ids(rs: List<&2, Reply>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      Reply.id(r) <> reply.ids(rest)

def frame.ids(fs: List<&2, Frame>) -> List<&2, Nat>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      Frame.id(f) <> frame.ids(rest)

def all_ok(fs: List<&2, Frame>, +max: Nat, +allowed: List<&2, Nat>) -> Bool:
  match fs:
    case Nil{}:
      True{}
    case +f <> rest:
      Bool.and(accepts(max, allowed, f), all_ok(rest, max, allowed))

def one(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def oks(fs: List<&2, Frame>, +max: Nat, +allowed: List<&2, Nat>) -> Nat:
  match fs:
    case Nil{}:
      0n
    case +f <> rest:
      Nat.add(one(accepts(max, allowed, f)), oks(rest, max, allowed))

type Typed is Data:
  Unnamed{}
  Named{served: Bool}

type Verdict is Data:
  Serve{}
  Duplicate{}
  Oversize{}
  Kindless{}
  NotServed{}

def admit.kind(k: Typed) -> Verdict:
  match k:
    case Unnamed{}:
      Kindless{}
    case Named{s}:
      match s:
        case True{}:
          Serve{}
        case False{}:
          NotServed{}

def admit.size(fits: Bool, k: Typed) -> Verdict:
  match fits:
    case True{}:
      admit.kind(k)
    case False{}:
      Oversize{}

def admit.fresh(fresh: Bool, +max: Nat, +len: Nat, k: Typed) -> Verdict:
  match fresh:
    case True{}:
      admit.size(Nat.is_le(len, max), k)
    case False{}:
      Duplicate{}

def admit(+max: Nat, fresh: Bool, +len: Nat, k: Typed) -> Verdict:
  admit.fresh(fresh, max, len, k)

def Verdict.serve(v: Verdict) -> Bool:
  match v:
    case Serve{}:
      True{}
    case Duplicate{}:
      False{}
    case Oversize{}:
      False{}
    case Kindless{}:
      False{}
    case NotServed{}:
      False{}

type Doc is Data:
  Doc{path: Nat, body: Nat}

def Doc.path(f: Doc) -> Nat:
  match f:
    case Doc{p, b}:
      p

def Doc.body(f: Doc) -> Nat:
  match f:
    case Doc{p, b}:
      b

def path.at(+ws: List<&2, Doc>, +p: Nat) -> Bool:
  match ws:
    case Nil{}:
      False{}
    case f <> rest:
      Nat.is_eq(Doc.path(f), p)

def read.go(ws: List<&2, Doc>, +p: Nat, hit: Bool) -> Maybe<&2, Nat>:
  match ws:
    case Nil{}:
      None{}
    case f <> +rest:
      match hit:
        case True{}:
          Some{Doc.body(f)}
        case False{}:
          read.go(rest, p, path.at(rest, p))

def read(+ws: List<&2, Doc>, +p: Nat) -> Maybe<&2, Nat>:
  read.go(ws, p, path.at(ws, p))

def m.eq(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a:
    case None{}:
      match b:
        case None{}:
          True{}
        case Some{y}:
          False{}
    case Some{x}:
      match b:
        case None{}:
          False{}
        case Some{y}:
          Nat.is_eq(x, y)

type One is Data:
  One{body: Maybe<&2, Nat>, clash: Bool}

def One.body(o: One) -> Maybe<&2, Nat>:
  match o:
    case One{b, c}:
      b

def One.clash(o: One) -> Bool:
  match o:
    case One{b, c}:
      c

def merge.at(child_changed: Bool, parent_changed: Bool, same: Bool, p: Maybe<&2, Nat>, c: Maybe<&2, Nat>) -> One:
  match child_changed:
    case False{}:
      One{p, False{}}
    case True{}:
      match parent_changed:
        case False{}:
          One{c, False{}}
        case True{}:
          match same:
            case True{}:
              One{p, False{}}
            case False{}:
              One{p, True{}}

def merge1(+p: Maybe<&2, Nat>, +b: Maybe<&2, Nat>, +c: Maybe<&2, Nat>) -> One:
  merge.at(Bool.not(m.eq(c, b)), Bool.not(m.eq(p, b)), m.eq(p, c), p, c)

type Plan is Data:
  Keep{taken: Bool}
  Clash{}
  Take{}
  Drop{}

def plan.file(c: Maybe<&2, Nat>) -> Plan:
  match c:
    case None{}:
      Drop{}
    case Some{x}:
      Take{}

def plan.at(calm: Bool, still: Bool, same: Bool, c: Maybe<&2, Nat>) -> Plan:
  match calm:
    case True{}:
      Keep{False{}}
    case False{}:
      match still:
        case True{}:
          plan.file(c)
        case False{}:
          match same:
            case True{}:
              Keep{True{}}
            case False{}:
              Clash{}

def plan(+p: Maybe<&2, Nat>, +b: Maybe<&2, Nat>, +c: Maybe<&2, Nat>) -> Plan:
  plan.at(m.eq(c, b), m.eq(p, b), m.eq(p, c), c)

def Plan.merge(x: Plan, p: Maybe<&2, Nat>, c: Maybe<&2, Nat>) -> One:
  match x:
    case Keep{t}:
      One{p, False{}}
    case Clash{}:
      One{p, True{}}
    case Take{}:
      One{c, False{}}
    case Drop{}:
      One{c, False{}}

type Back is Data:
  Back{ws: List<&2, Doc>, clashes: List<&2, Nat>}

def Back.ws(x: Back) -> List<&2, Doc>:
  match x:
    case Back{w, c}:
      w

def Back.clashes(x: Back) -> List<&2, Nat>:
  match x:
    case Back{w, c}:
      c

def back.file(+k: Nat, m: Maybe<&2, Nat>) -> List<&2, Doc>:
  match m:
    case None{}:
      Nil{}
    case Some{v}:
      [Doc{k, v}]

def back.clash(+k: Nat, c: Bool) -> List<&2, Nat>:
  match c:
    case True{}:
      [k]
    case False{}:
      Nil{}

def back.add(+k: Nat, +o: One, x: Back) -> Back:
  match x:
    case Back{w, c}:
      Back{List.append(&2, Doc, back.file(k, One.body(o)), w), List.append(&2, Nat, back.clash(k, One.clash(o)), c)}

def back(ks: List<&2, Nat>, +par: List<&2, Doc>, +base: List<&2, Doc>, +child: List<&2, Doc>) -> Back:
  match ks:
    case Nil{}:
      Back{Nil{}, Nil{}}
    case +k <> rest:
      back.add(k, merge1(read(par, k), read(base, k), read(child, k)), back(rest, par, base, child))
