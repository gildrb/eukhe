# eukhe: the proof of LAW headless_task_incomplete_iff_unfinished
#
# PROOF: project the incomplete result from the shared case analysis.

import Base
import ../../bend/headless_task.bend as Ht
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask
import ./base.bend as TaskBase

def task.incomplete(+f: Ht.Facts, outcomes: TaskBase.task.Outcomes(f)) -> {SpT.incomplete(Ht.decide(f)) == SpT.unfinished(f) : Bool}:
  (_, remaining) = outcomes
  (incomplete, _) = remaining
  incomplete

def HeadlessTask.headless_task_incomplete_iff_unfinished(f):
  task.incomplete(f, TaskBase.task.outcomes(f))
