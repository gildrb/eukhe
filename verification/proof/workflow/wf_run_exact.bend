import Base
import ../../laws/workflow/model.bend as Workflow
import ./base.bend as LA

def Workflow.wf_run_exact(es, p):
  LA.pw.run_exact(es, p)
