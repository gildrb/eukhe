import Base
import ./wire.bend as W
import ./dash_policy.bend as Dp

def get_req(s: String) -> W.Dec<String>:
  W.get_str(s)

def tag(v: Dp.Verdict) -> Nat:
  match v:
    case Dp.ForSession{}:
      0n
    case Dp.ForCatalog{}:
      1n
    case Dp.NotRun{}:
      2n

def answer(+n: String) -> String:
  W.put_nat(tag(Dp.verdict(n)), "")

def ffi.done(n: String, end: Bool) -> String:
  match end:
    case True{}:
      answer(n)
    case False{}:
      W.err("dash_policy: malformed request")

def ffi.got(r: W.Dec<String>) -> String:
  match r:
    case W.Got{n, +s}:
      ffi.done(n, W.end(s))
    case W.Bad{}:
      W.err("dash_policy: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
