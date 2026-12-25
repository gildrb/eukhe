import Base
import ./wire.bend as W
import ./slash_suggest.bend as Ss

type Req is Data:
  QSuggest{typed: String, names: List<&2, String>}

def get_req.names(w: String, r: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match r:
    case W.Got{cs, s}:
      W.Got{QSuggest{w, cs}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.typed(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{w, s}:
      get_req.names(w, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.typed(W.get_str(s))

def put_answer(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{j}:
      W.put_nat(1n, W.put_nat(j, ""))

def answer(q: Req) -> String:
  match q:
    case QSuggest{w, cs}:
      put_answer(Ss.suggest(w, cs))

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("slash_suggest: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("slash_suggest: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
