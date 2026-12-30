import Base
import ./wire.bend as W
import ./stop.bend as S
import ./run/recovery.bend as MRecovery

type Ask is Data:
  AskWalk{cut: Bool, text: Bool, broken: Bool, pending: Bool, window: Nat, catalog: Nat, prompt: Nat, out: Nat, cuttable: Bool}
  AskRounds{max: Nat, done: Nat}

def facts(cut: Bool, text: Bool, broken: Bool, pending: Bool, +window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat, cuttable: Bool) -> S.Facts:
  S.Facts{cut, text, broken, pending, MRecovery.bound(window, catalog, prompt, out), cuttable}

def get_walk.cuttable(c: Bool, t: Bool, b: Bool, p: Bool, w: Nat, ca: Nat, pr: Nat, o: Nat, d: W.Dec<Bool>) -> W.Dec<Ask>:
  match d:
    case W.Got{cu, r}:
      W.Got{AskWalk{c, t, b, p, w, ca, pr, o, cu}, r}
    case W.Bad{}:
      W.Bad{}

def get_walk.out(c: Bool, t: Bool, b: Bool, p: Bool, w: Nat, ca: Nat, pr: Nat, d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{o, r}:
      get_walk.cuttable(c, t, b, p, w, ca, pr, o, W.get_bool(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.prompt(c: Bool, t: Bool, b: Bool, p: Bool, w: Nat, ca: Nat, d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{pr, r}:
      get_walk.out(c, t, b, p, w, ca, pr, W.get_nat(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.catalog(c: Bool, t: Bool, b: Bool, p: Bool, w: Nat, d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{ca, r}:
      get_walk.prompt(c, t, b, p, w, ca, W.get_nat(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.window(c: Bool, t: Bool, b: Bool, p: Bool, d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{w, r}:
      get_walk.catalog(c, t, b, p, w, W.get_nat(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.pending(c: Bool, t: Bool, b: Bool, d: W.Dec<Bool>) -> W.Dec<Ask>:
  match d:
    case W.Got{p, r}:
      get_walk.window(c, t, b, p, W.get_nat(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.broken(c: Bool, t: Bool, d: W.Dec<Bool>) -> W.Dec<Ask>:
  match d:
    case W.Got{b, r}:
      get_walk.pending(c, t, b, W.get_bool(r))
    case W.Bad{}:
      W.Bad{}

def get_walk.text(c: Bool, d: W.Dec<Bool>) -> W.Dec<Ask>:
  match d:
    case W.Got{t, r}:
      get_walk.broken(c, t, W.get_bool(r))
    case W.Bad{}:
      W.Bad{}

def get_walk(d: W.Dec<Bool>) -> W.Dec<Ask>:
  match d:
    case W.Got{c, r}:
      get_walk.text(c, W.get_bool(r))
    case W.Bad{}:
      W.Bad{}

def get_rounds.done(m: Nat, d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{n, r}:
      W.Got{AskRounds{m, n}, r}
    case W.Bad{}:
      W.Bad{}

def get_rounds(d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{m, r}:
      get_rounds.done(m, W.get_nat(r))
    case W.Bad{}:
      W.Bad{}

def get_ask.tag(d: W.Dec<Nat>) -> W.Dec<Ask>:
  match d:
    case W.Got{n, r}:
      match n:
        case 0n:
          get_walk(W.get_bool(r))
        case 1n:
          get_rounds(W.get_nat(r))
        case 2n+k:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_ask(s: String) -> W.Dec<Ask>:
  get_ask.tag(W.get_nat(s))

def put_pick(p: S.Pick, rest: String) -> String:
  match p:
    case S.Stands{}:
      W.put_nat(0n, rest)
    case S.Goes{d}:
      match d:
        case S.LengthStop{}:
          W.put_nat(1n, rest)
        case S.EmptyStop{}:
          W.put_nat(2n, rest)
        case S.MarkupStop{}:
          W.put_nat(3n, rest)
        case S.PendingWork{}:
          W.put_nat(4n, rest)
    case S.Drops{}:
      W.put_nat(5n, rest)

def put_text(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      W.put_nat(0n, rest)
    case Some{t}:
      W.put_nat(1n, W.put_str(t, rest))

def answer(a: Ask) -> String:
  match a:
    case AskWalk{c, t, b, p, +w, +ca, +pr, +o, cu}:
      put_pick(S.walk(facts(c, t, b, p, w, ca, pr, o, cu)), "")
    case AskRounds{m, d}:
      put_text(S.rounds(m, d), "")

def ffi.done(a: Ask, end: Bool) -> String:
  match end:
    case True{}:
      answer(a)
    case False{}:
      W.err("stop: malformed request")

def ffi.got(r: W.Dec<Ask>) -> String:
  match r:
    case W.Got{a, +s}:
      ffi.done(a, W.end(s))
    case W.Bad{}:
      W.err("stop: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_ask(input))
