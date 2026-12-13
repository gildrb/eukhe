# eukhe: the proof of LAW autonomous_continues_iff

import Base
import ../../bend/autonomous.bend as Au
import ../../spec/autonomous/autonomous.bend as SpA
import ../../laws/autonomous.bend as Autonomous
import ./base.bend as LAAutonomous

def au.continues(+f: Au.Facts, outcomes: LAAutonomous.au.Outcomes(f)) -> {SpA.is_continue(Au.decide(f)) == SpA.continues(f) : Bool}:
  (_, active) = outcomes
  (continues, _) = active
  continues

def Autonomous.autonomous_continues_iff(f):
  au.continues(f, LAAutonomous.au.outcomes(f))
