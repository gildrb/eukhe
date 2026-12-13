# eukhe: the proof of LAW work_left_continue_costs_one_step
#
# PROOF: project the cost result from the shared case analysis.

import Base
import ../../bend/work_left.bend as Wl
import ../../spec/agents/work_left.bend as SpL
import ../../laws/work_left.bend as WorkLeft
import ./base.bend as WorkBase

def work.cost(+f: Wl.Facts, outcomes: WorkBase.work.Outcomes(f)) -> {SpL.steps_before(f, Wl.decide(f)) == SpL.left_of(f) : Nat}:
  (_, remaining) = outcomes
  (cost, _) = remaining
  cost

def WorkLeft.work_left_continue_costs_one_step(f):
  work.cost(f, WorkBase.work.outcomes(f))
