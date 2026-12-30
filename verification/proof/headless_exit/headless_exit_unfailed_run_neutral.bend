import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit

def HeadlessExit.headless_exit_unfailed_run_neutral(cf, w, p, c, ba):
  match cf:
    case True{}:
      {==}
    case False{}:
      match w:
        case Hx.Quiet{}:
          {==}
        case Hx.GaveUp{}:
          {==}
        case Hx.BudgetDeadline{}:
          match ba:
            case True{}:
              {==}
            case False{}:
              {==}
