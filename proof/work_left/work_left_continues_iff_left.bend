# eukhe: the proof of LAW work_left_continues_iff_left
#
# PROOF: project the continue_due result from the shared case analysis.

import Base
import ../../bend/work_left.bend as Wl
import ../../spec/agents/work_left.bend as SpL
import ../../laws/work_left.bend as WorkLeft
import ./base.bend as WorkBase

def work.continue_due(+f: Wl.Facts, outcomes: WorkBase.work.Outcomes(f)) -> {SpL.continues(Wl.decide(f)) == SpL.continue_due(f) : Bool}:
  (_, remaining) = outcomes
  (_, continue_due) = remaining
  continue_due

def WorkLeft.work_left_continues_iff_left(f):
  work.continue_due(f, WorkBase.work.outcomes(f))
