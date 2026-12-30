import Base
import ./wire.bend as W
import ./account.bend as A

def marks.cons(m: A.Mark, r: Maybe<&2, List<&2, A.Mark>>) -> Maybe<&2, List<&2, A.Mark>>:
  match r:
    case None{}:
      None{}
    case Some{ms}:
      Some{m <> ms}

def marks(xs: List<&2, Nat>) -> Maybe<&2, List<&2, A.Mark>>:
  match xs:
    case Nil{}:
      Some{[]}
    case k <> rest:
      match k:
        case 0n:
          marks.cons(A.Free{}, marks(rest))
        case 1n:
          match rest:
            case Nil{}:
              None{}
            case t <> more:
              marks.cons(A.Until{t}, marks(more))
        case 2n:
          marks.cons(A.Dead{}, marks(rest))
        case 3n+q:
          None{}

def parse.marks(+now: Nat, +cap: Nat, +waits: Nat, r: Maybe<&2, List<&2, A.Mark>>) -> Maybe<&2, A.In>:
  match r:
    case None{}:
      None{}
    case Some{ms}:
      Some{A.In{now, cap, waits, ms}}

def parse(xs: List<&2, Nat>) -> Maybe<&2, A.In>:
  match xs:
    case Nil{}:
      None{}
    case now <> t:
      match t:
        case Nil{}:
          None{}
        case cap <> u:
          match u:
            case Nil{}:
              None{}
            case waits <> rest:
              parse.marks(now, cap, waits, marks(rest))

def get_req(s: String) -> W.Dec<List<&2, Nat>>:
  W.get_list(~Nat, ~W.get_nat, s)

def put_choice(c: A.Choice) -> String:
  match c:
    case A.Use{a}:
      W.put_nat(0n, W.put_nat(a, ""))
    case A.Hold{a, until}:
      W.put_nat(1n, W.put_nat(a, W.put_nat(until, "")))
    case A.Quota{a, until}:
      W.put_nat(2n, W.put_nat(a, W.put_nat(until, "")))
    case A.Login{}:
      W.put_nat(3n, "")

def ffi.parsed(r: Maybe<&2, A.In>) -> String:
  match r:
    case None{}:
      W.err("account: malformed request")
    case Some{x}:
      put_choice(A.choose(x))

def ffi.done(xs: List<&2, Nat>, end: Bool) -> String:
  match end:
    case True{}:
      ffi.parsed(parse(xs))
    case False{}:
      W.err("account: malformed request")

def ffi.got(r: W.Dec<List<&2, Nat>>) -> String:
  match r:
    case W.Got{xs, +s}:
      ffi.done(xs, W.end(s))
    case W.Bad{}:
      W.err("account: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
