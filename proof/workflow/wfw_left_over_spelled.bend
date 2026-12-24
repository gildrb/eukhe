import Base
import ../../laws/workflow/model.bend as Workflow
import ./wfw_answers_spelled/spell.bend as SP

def Workflow.wfw_left_over_spelled(q, fits, c, rest):
  SP.sp.ffi(q, SCon{c, rest}, fits)
