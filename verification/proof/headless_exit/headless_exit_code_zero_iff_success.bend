import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit

def HeadlessExit.headless_exit_code_zero_iff_success(c):
  match c:
    case Hx.CAnswered{}:
      ({==}, {==})
    case Hx.CCommandFailed{}:
      ({==}, {==})
    case Hx.CGaveUp{}:
      ({==}, {==})
    case Hx.CRunFailed{r}:
      ({==}, {==})
    case Hx.CProviderError{}:
      ({==}, {==})
    case Hx.CAborted{}:
      ({==}, {==})
    case Hx.CUnfinished{}:
      ({==}, {==})
    case Hx.CSlashFailed{}:
      ({==}, {==})
    case Hx.CCompactionFailed{}:
      ({==}, {==})
    case Hx.CBudgetLimited{}:
      ({==}, {==})
    case Hx.CBudgetUnanswered{}:
      ({==}, {==})
