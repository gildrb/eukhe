# eukhe: proof of WA4, projecting only the old concurrency guarantee.

import Base
import ../../bend/workflow.bend as W
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/wf_limits_effective.bend as Limits
import ./base.bend as P

def Laws.wa_concurrency_effective(c, cap):
  P.concurrency.ok(W.effective(W.Limits{c, 0n}, cap), c, cap, Old.wf_limits_effective(c, 0n, cap))
