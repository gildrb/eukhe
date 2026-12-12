# eukhe: the proof of LAW call_lift_refines_spec

import Base
import ../../laws/call_lift.bend as CallLift
import ./base/refines.bend as LCallLiftRefines

def CallLift.call_lift_refines_spec(t, c):
  LCallLiftRefines.clm.refines(t, c)
