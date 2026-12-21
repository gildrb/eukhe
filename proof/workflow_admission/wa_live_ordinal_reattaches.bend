# eukhe: proof of WA1 for live ordinals.

import Base
import ../../bend/workflow.bend as W
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/wf_live_ordinal_reattaches.bend as Live
import ./base.bend as P

def Laws.wa_live_ordinal_reattaches(s, k, rows, live):
  P.project.answer(Some{s}, k, rows, W.Reattach{}, W.Pool{0n, 1n}, Old.wf_live_ordinal_reattaches(s, k, rows, W.Pool{0n, 1n}, live))
