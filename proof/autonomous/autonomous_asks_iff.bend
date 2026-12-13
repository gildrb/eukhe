# eukhe: the proof of LAW autonomous_asks_iff

import Base
import ../../bend/autonomous.bend as Au
import ../../spec/autonomous/autonomous.bend as SpA
import ../../laws/autonomous.bend as Autonomous
import ./base.bend as LAAutonomous

def au.asks(+f: Au.Facts, outcomes: LAAutonomous.au.Outcomes(f)) -> {SpA.is_ask(Au.decide(f)) == SpA.asks(f) : Bool}:
  (_, active) = outcomes
  (_, checked) = active
  (_, judged) = checked
  (asks, _) = judged
  asks

def Autonomous.autonomous_asks_iff(f):
  au.asks(f, LAAutonomous.au.outcomes(f))
