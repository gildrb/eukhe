# eukhe: the proof of LAW autonomous_off_iff

import Base
import ../../bend/autonomous.bend as Au
import ../../spec/autonomous/autonomous.bend as SpA
import ../../laws/autonomous.bend as Autonomous
import ./base.bend as LAAutonomous

def au.off(+f: Au.Facts, outcomes: LAAutonomous.au.Outcomes(f)) -> {SpA.is_off(Au.decide(f)) == SpA.off(f) : Bool}:
  (off, _) = outcomes
  off

def Autonomous.autonomous_off_iff(f):
  au.off(f, LAAutonomous.au.outcomes(f))
