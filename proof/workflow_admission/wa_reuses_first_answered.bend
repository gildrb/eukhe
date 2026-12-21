# eukhe: proof of WA2, including earlier misses and later duplicates.

import Base
import ../../bend/workflow.bend as W
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/wf_reuses_first_answered.bend as Reuse
import ./base.bend as P

def Laws.wa_reuses_first_answered(k, pre, s, post, first, answered):
  P.project.answer(None{}, k, List.append(&2, W.Row, pre, W.Row{k, s} <> post), W.Reuse{List.length(&2, W.Row, pre)}, W.Pool{0n, 1n}, Old.wf_reuses_first_answered(k, pre, s, post, W.Pool{0n, 1n}, first, answered))
