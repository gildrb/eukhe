# eukhe: proof of the compiled entry's whole-request reply bytes.

import Base
import ../../bend/ffi_workflow_admission.bend as F
import ../../laws/workflow_admission.bend as Laws
import ./base.bend as P

def Laws.wa_answers_spelled(q, fits):
  Equal.trans(String, F.ffi(Laws.wa_spell_req(q, "")), F.answer(q), Laws.wa_spell_answer(q), P.entry.spelled(q, "", fits), P.answer.spelled(q))
