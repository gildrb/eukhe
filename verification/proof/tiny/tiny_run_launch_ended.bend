import Base
import ../../bend/tiny.bend as Tn
import ../../laws/tiny/elect.bend as TinyElect

def TinyElect.tiny_run_launch_ended(m, f):
  match f:
    case Tn.First{}:
      ({==}, ({==}, ({==}, {==})))
    case Tn.Again{}:
      ({==}, ({==}, ({==}, {==})))
