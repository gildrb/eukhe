# eukhe: the proof of LAW headless_task_incomplete_iff_unfinished
#
# PROOF: case analysis on the cause, the acted fact and the reading: each side computes.

import Base
import ../../bend/headless_exit.bend as Hx
import ../../bend/headless_task.bend as Ht
import ../../bend/ffi_headless_exit.bend as FHx
import ../../bend/ffi_headless_task.bend as FHt
import ../../bend/wire.bend as Wr
import ../../spec/durable/headless_wire.bend as SpW
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask

def HeadlessTask.headless_task_incomplete_iff_unfinished(f):
  match f:
    case Ht.Facts{c, a, r}:
      match c:
        case Hx.CAnswered{}:
          match a:
            case True{}:
              match r:
                case Ht.RUnasked{}:
                  {==}
                case Ht.RDone{}:
                  {==}
                case Ht.RLeft{}:
                  {==}
                case Ht.RUnjudged{}:
                  {==}
            case False{}:
              {==}
        case Hx.CCommandFailed{}:
          {==}
        case Hx.CGaveUp{}:
          {==}
        case Hx.CRunFailed{x}:
          {==}
        case Hx.CProviderError{}:
          {==}
        case Hx.CAborted{}:
          {==}
        case Hx.CUnfinished{}:
          {==}
        case Hx.CSlashFailed{}:
          {==}
        case Hx.CCompactionFailed{}:
          {==}
        case Hx.CBudgetLimited{}:
          {==}
        case Hx.CBudgetUnanswered{}:
          {==}
