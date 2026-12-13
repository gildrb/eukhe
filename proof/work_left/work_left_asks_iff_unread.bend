# eukhe: the proof of LAW work_left_asks_iff_unread
#
# PROOF: project the ask result from the shared case analysis.

import Base
import ../../bend/work_left.bend as Wl
import ../../spec/agents/work_left.bend as SpL
import ../../laws/work_left.bend as WorkLeft
import ./base.bend as WorkBase

def work.ask(+f: Wl.Facts, outcomes: WorkBase.work.Outcomes(f)) -> {SpL.asks(Wl.decide(f)) == SpL.ask_due(f) : Bool}:
  (ask, _) = outcomes
  ask

def WorkLeft.work_left_asks_iff_unread(f):
  work.ask(f, WorkBase.work.outcomes(f))
