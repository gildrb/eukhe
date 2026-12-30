import Base
import ./wire.bend as W
import ./wire_flat.bend as Fl
import ./path_policy.bend as Pp
import ./path_own.bend as Po

type Req is Data:
  Req{rs: List<&2, Po.Rule>, at: List<&2, Nat>, c: Pp.Cls, w: Bool}

def rule.of(xs: List<&2, Nat>) -> Maybe<&2, Po.Rule>:
  match xs:
    case Nil{}:
      None{}
    case t <> p:
      match t:
        case 0n:
          Some{Po.Tree{p}}
        case 1n:
          Some{Po.Dir{p}}
        case 2n+u:
          None{}

def rules.cons(m: Maybe<&2, Po.Rule>, ms: Maybe<&2, List<&2, Po.Rule>>) -> Maybe<&2, List<&2, Po.Rule>>:
  match m ms:
    case Some{r} Some{rs}:
      Some{r <> rs}
    case Some{r} None{}:
      None{}
    case None{} Some{rs}:
      None{}
    case None{} None{}:
      None{}

def rules.of(xss: List<&2, List<&2, Nat>>) -> Maybe<&2, List<&2, Po.Rule>>:
  match xss:
    case Nil{}:
      Some{Nil{}}
    case xs <> rest:
      rules.cons(rule.of(xs), rules.of(rest))

def rules.flat(m: Maybe<&2, List<&2, List<&2, Nat>>>) -> Maybe<&2, List<&2, Po.Rule>>:
  match m:
    case None{}:
      None{}
    case Some{xss}:
      rules.of(xss)

def cls.of(n: Nat) -> Maybe<&2, Pp.Cls>:
  match n:
    case 0n:
      Some{Pp.Inside{}}
    case 1n:
      Some{Pp.Outside{}}
    case 2n:
      Some{Pp.Protected{}}
    case 3n:
      Some{Pp.Secret{}}
    case 4n+u:
      None{}

def cls(c: Pp.Cls) -> Nat:
  match c:
    case Pp.Inside{}:
      0n
    case Pp.Outside{}:
      1n
    case Pp.Protected{}:
      2n
    case Pp.Secret{}:
      3n

def get_ns(s: String) -> W.Dec<List<&2, Nat>>:
  W.get_list(~Nat, ~W.get_nat, s)

def get_req.w(rs: List<&2, Po.Rule>, at: List<&2, Nat>, c: Pp.Cls, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{w, s}:
      W.Got{Req{rs, at, c, w}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.c(rs: List<&2, Po.Rule>, at: List<&2, Nat>, m: Maybe<&2, Pp.Cls>, s: String) -> W.Dec<Req>:
  match m:
    case None{}:
      W.Bad{}
    case Some{c}:
      get_req.w(rs, at, c, W.get_bool(s))

def get_req.cls(rs: List<&2, Po.Rule>, at: List<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{k, s}:
      get_req.c(rs, at, cls.of(k), s)
    case W.Bad{}:
      W.Bad{}

def get_req.at(rs: List<&2, Po.Rule>, r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{at, s}:
      get_req.cls(rs, at, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.rs(m: Maybe<&2, List<&2, Po.Rule>>, s: String) -> W.Dec<Req>:
  match m:
    case None{}:
      W.Bad{}
    case Some{rs}:
      get_req.at(rs, get_ns(s))

def get_req.rules(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{ns, s}:
      get_req.rs(rules.flat(Fl.unflat(ns)), s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.rules(get_ns(s))

def put_wc(x: Po.Wc, rest: String) -> String:
  match x:
    case Po.Judged{c}:
      W.put_nat(0n, W.put_nat(cls(c), rest))
    case Po.Own{i}:
      W.put_nat(1n, W.put_nat(i, rest))

def answer(q: Req) -> String:
  match q:
    case Req{rs, at, c, w}:
      put_wc(Po.class(rs, at, c, w), "")

def malformed() -> String:
  W.err("path_own: malformed request")

def run.end(whole: Bool, q: Req) -> String:
  match whole:
    case True{}:
      answer(q)
    case False{}:
      malformed()

def run(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, s}:
      run.end(W.end(s), q)
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  run(get_req(input))
