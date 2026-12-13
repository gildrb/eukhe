# eukhe: the proof of LAW autonomous_holds_iff

import Base
import ../../bend/autonomous.bend as Au
import ../../spec/autonomous/autonomous.bend as SpA
import ../../laws/autonomous.bend as Autonomous
import ./base.bend as LAAutonomous

def au.holds(+f: Au.Facts, outcomes: LAAutonomous.au.Outcomes(f)) -> {SpA.is_hold(Au.decide(f)) == SpA.holds(f) : Bool}:
  (_, active) = outcomes
  (_, checked) = active
  (holds, _) = checked
  holds

def Autonomous.autonomous_holds_iff(f):
  au.holds(f, LAAutonomous.au.outcomes(f))
