# eukhe: the proof of LAW autonomous_finishes_iff

import Base
import ../../bend/autonomous.bend as Au
import ../../spec/autonomous/autonomous.bend as SpA
import ../../laws/autonomous.bend as Autonomous
import ./base.bend as LAAutonomous

def au.finishes(+f: Au.Facts, outcomes: LAAutonomous.au.Outcomes(f)) -> {SpA.is_finish(Au.decide(f)) == SpA.finishes(f) : Bool}:
  (_, active) = outcomes
  (_, checked) = active
  (_, judged) = checked
  (_, finishes) = judged
  finishes

def Autonomous.autonomous_finishes_iff(f):
  au.finishes(f, LAAutonomous.au.outcomes(f))
