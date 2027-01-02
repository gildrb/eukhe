import Base
import ../../bend/owner.bend as O
import ../../laws/owner.bend as L

def L.owner_job_exit_ran(mode):
  match mode:
    case O.ModeResume{}:
      {==}
    case O.ModeStop{}:
      {==}
