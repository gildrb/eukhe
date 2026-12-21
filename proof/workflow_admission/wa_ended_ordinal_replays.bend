# eukhe: proof of WA1 for ended ordinals.

import Base
import ../../bend/workflow.bend as W
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/wf_ended_ordinal_replays.bend as Ended
import ./base.bend as P

def Laws.wa_ended_ordinal_replays(s, k, rows, ended):
  P.project.answer(Some{s}, k, rows, W.Ended{}, W.Pool{0n, 1n}, Old.wf_ended_ordinal_replays(s, k, rows, W.Pool{0n, 1n}, ended))
