import Base
import ../../bend/call_lift.bend as Cl
import ../../laws/call_lift.bend as CallLift
import ./base/lookup.bend as LCallLiftLookup

def CallLift.call_lift_first_step(pre, post, x, b, o, before):
  LCallLiftLookup.cll.step_found(pre, post, x, b, o, before)
