# eukhe: proof of WA3 for arbitrary earlier rows without an answer.

import Base
import ../../bend/workflow.bend as W
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/wf_spawns_within_budget.bend as Spawn
import ./base.bend as P

def Laws.wa_uncached_call_spawns(k, rows, miss):
  P.project.answer(None{}, k, rows, W.Spawn{}, W.Pool{1n, 0n}, Old.wf_spawns_within_budget(k, rows, 0n, 0n, miss))
