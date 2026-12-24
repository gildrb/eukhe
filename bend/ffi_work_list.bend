import Base
import ./wire.bend as W
import ./work_list.bend as Wl

def get_req(s: String) -> W.Dec<List<&2, Bool>>:
  W.get_list(~Bool, ~W.get_bool, s)

def put_outcome(o: Wl.Outcome) -> String:
  match o:
    case Wl.Finished{}:
      W.put_nat(0n, "")
    case Wl.Stopped{xs}:
      W.put_nat(1n, W.put_list(~Nat, ~W.put_nat, xs, ""))

def answer(done: List<&2, Bool>) -> String:
  put_outcome(Wl.outcome(done))

def ffi.done(done: List<&2, Bool>, end: Bool) -> String:
  match end:
    case True{}:
      answer(done)
    case False{}:
      W.err("work_list: malformed request")

def ffi.got(r: W.Dec<List<&2, Bool>>) -> String:
  match r:
    case W.Got{done, +s}:
      ffi.done(done, W.end(s))
    case W.Bad{}:
      W.err("work_list: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
