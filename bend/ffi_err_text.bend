import Base
import ./wire.bend as W
import ./err_text.bend as E

type Req is Data:
  Req{rule: E.Rule, texts: List<&2, String>}

def get_rule.tag(r: W.Dec<Nat>) -> W.Dec<E.Rule>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          W.Got{E.RLimit{}, s}
        case 1n:
          W.Got{E.RTransient{}, s}
        case 2n:
          W.Got{E.RCodexTerminal{}, s}
        case 3n:
          W.Got{E.RCodexRetryable{}, s}
        case 4n:
          W.Got{E.RCodexUsage{}, s}
        case 5n:
          W.Got{E.RTimeout{}, s}
        case 6n+k:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_req.texts(rule: E.Rule, r: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match r:
    case W.Got{ts, s}:
      W.Got{Req{rule, ts}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.rule(r: W.Dec<E.Rule>) -> W.Dec<Req>:
  match r:
    case W.Got{rule, s}:
      get_req.texts(rule, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.rule(get_rule.tag(W.get_nat(s)))

def answer(q: Req) -> String:
  match q:
    case Req{rule, ts}:
      W.put_bool(E.holds(rule, ts), "")

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("err_text: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("err_text: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
