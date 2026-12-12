# eukhe: the proof of LAW headless_task_unfinished_exits_one
#
# PROOF: case analysis: an answer with work left computes to exit 1 incomplete; every other case contradicts the premise.

import Base
import ../../bend/headless_exit.bend as Hx
import ../../bend/headless_task.bend as Ht
import ../../bend/ffi_headless_exit.bend as FHx
import ../../bend/ffi_headless_task.bend as FHt
import ../../bend/wire.bend as Wr
import ../../spec/durable/headless_wire.bend as SpW
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask
import ../base/logic/logic.bend as LLogicLogic

def HeadlessTask.headless_task_unfinished_exits_one(f, h):
  match f:
    case Ht.Facts{c, a, r}:
      match c:
        case Hx.CAnswered{}:
          match a:
            case True{}:
              match r:
                case Ht.RUnasked{}:
                  LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RUnasked{}}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
                case Ht.RDone{}:
                  LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RDone{}}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
                case Ht.RLeft{}:
                  {==}
                case Ht.RUnjudged{}:
                  LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RUnjudged{}}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
            case False{}:
              LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CAnswered{}, False{}, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CCommandFailed{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CCommandFailed{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CGaveUp{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CGaveUp{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CRunFailed{x}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CRunFailed{x}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CProviderError{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CProviderError{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CAborted{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CAborted{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CUnfinished{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CUnfinished{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CSlashFailed{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CSlashFailed{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CCompactionFailed{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CCompactionFailed{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CBudgetLimited{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CBudgetLimited{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
        case Hx.CBudgetUnanswered{}:
          LLogicLogic.absurd({Ht.decide(Ht.Facts{Hx.CBudgetUnanswered{}, a, r}) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}, h)
