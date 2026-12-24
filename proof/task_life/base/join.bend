import Base
import ../../../bend/task_life.bend as Tl
import ../../../spec/durable/task_life.bend as Sp

def tlj.count_keep(xs: List<&2, Bool>) -> {Sp.count(Tl.keep_all(xs)) == 0n : Nat}:
  match xs:
    case Nil{}:
      {==}
    case x <> t:
      tlj.count_keep(t)
