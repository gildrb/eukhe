import Base
import ../../laws/workflow/model.bend as Workflow
import ./base.bend as LA

def Workflow.wf_step_exact(e, p):
  LA.pw.step_exact(e, p)
