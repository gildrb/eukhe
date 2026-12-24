import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit

def HeadlessExit.headless_exit_gave_up_fails(cf, r, p, c, ba):
  match cf:
    case True{}:
      {==}
    case False{}:
      {==}
