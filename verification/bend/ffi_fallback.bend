import Base
import ./wire.bend as W
import ./fallback.bend as F

type Parts is Data:
  Parts{head: List<&2, Nat>, rest: List<&2, Nat>}

def split.cons(x: Nat, r: Maybe<&2, Parts>) -> Maybe<&2, Parts>:
  match r:
    case None{}:
      None{}
    case Some{p}:
      match p:
        case Parts{a, b}:
          Some{Parts{x <> a, b}}

def split(n: Nat, xs: List<&2, Nat>) -> Maybe<&2, Parts>:
  match n:
    case 0n:
      Some{Parts{[], xs}}
    case 1n+p:
      match xs:
        case Nil{}:
          None{}
        case x <> t:
          split.cons(x, split(p, t))

def parse.cut_defaults(k: F.Why, cands: List<&2, Nat>, r: Maybe<&2, Parts>) -> Maybe<&2, F.In>:
  match r:
    case None{}:
      None{}
    case Some{p}:
      match p:
        case Parts{defaults, tried}:
          Some{F.In{k, cands, defaults, tried}}

def parse.defaults(k: F.Why, cands: List<&2, Nat>, xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match xs:
    case Nil{}:
      None{}
    case n <> t:
      parse.cut_defaults(k, cands, split(n, t))

def parse.cut(k: F.Why, r: Maybe<&2, Parts>) -> Maybe<&2, F.In>:
  match r:
    case None{}:
      None{}
    case Some{p}:
      match p:
        case Parts{cands, rest}:
          parse.defaults(k, cands, rest)

def parse.lists(k: F.Why, xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match xs:
    case Nil{}:
      None{}
    case n <> t:
      parse.cut(k, split(n, t))

def parse.failed(xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match xs:
    case Nil{}:
      None{}
    case n <> t:
      match t:
        case Nil{}:
          None{}
        case r <> u:
          parse.lists(F.Failed{n, r}, u)

def parse.quota(xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match xs:
    case Nil{}:
      None{}
    case u <> t:
      parse.lists(F.Quota{u}, t)

def parse.kind(k: Nat, xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match k:
    case 0n:
      parse.failed(xs)
    case 1n:
      parse.lists(F.Login{}, xs)
    case 2n:
      parse.quota(xs)
    case 3n:
      parse.lists(F.Unset{}, xs)
    case 4n+q:
      None{}

def parse(xs: List<&2, Nat>) -> Maybe<&2, F.In>:
  match xs:
    case Nil{}:
      None{}
    case k <> t:
      parse.kind(k, t)

def get_req(s: String) -> W.Dec<List<&2, Nat>>:
  W.get_list(~Nat, ~W.get_nat, s)

def put_why(k: F.Why, rest: String) -> String:
  match k:
    case F.Failed{n, retries}:
      W.put_nat(0n, W.put_nat(n, W.put_nat(retries, rest)))
    case F.Login{}:
      W.put_nat(1n, rest)
    case F.Quota{until}:
      W.put_nat(2n, W.put_nat(until, rest))
    case F.Unset{}:
      W.put_nat(3n, rest)

def put_choice(c: F.Choice) -> String:
  match c:
    case F.Keep{}:
      W.put_nat(0n, "")
    case F.Switch{m}:
      W.put_nat(1n, W.put_nat(m, ""))
    case F.Hold{until}:
      W.put_nat(2n, W.put_nat(until, ""))
    case F.End{k}:
      W.put_nat(3n, put_why(k, ""))

def ffi.parsed(r: Maybe<&2, F.In>) -> String:
  match r:
    case None{}:
      W.err("fallback: malformed request")
    case Some{x}:
      put_choice(F.choose(x))

def ffi.done(xs: List<&2, Nat>, end: Bool) -> String:
  match end:
    case True{}:
      ffi.parsed(parse(xs))
    case False{}:
      W.err("fallback: malformed request")

def ffi.got(r: W.Dec<List<&2, Nat>>) -> String:
  match r:
    case W.Got{xs, +s}:
      ffi.done(xs, W.end(s))
    case W.Bad{}:
      W.err("fallback: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
