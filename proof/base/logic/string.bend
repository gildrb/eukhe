import Base
import ../../../bend/wire.bend as Wr

def wn_emit(ds: List<&2, Nat>, acc: String) -> String:
  match ds:
    case Nil{}:
      acc
    case Con{d, t}:
      wn_emit(t, SCon{Wr.dchar(d), acc})

def wr_app(a: String, rest: String) -> String:
  match a:
    case SNil{}:
      rest
    case SCon{c, t}:
      SCon{c, wr_app(t, rest)}

def wr_items(xs: List<&2, Nat>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      Wr.put_nat(x, wr_items(t, rest))
