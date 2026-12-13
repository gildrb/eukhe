# eukhe: the proof of LAW headless_task_unjudged_iff_unread
#
# PROOF: project the unjudged result from the shared case analysis.

import Base
import ../../bend/headless_task.bend as Ht
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask
import ./base.bend as TaskBase

def task.unjudged(+f: Ht.Facts, outcomes: TaskBase.task.Outcomes(f)) -> {SpT.unjudged_task(Ht.decide(f)) == SpT.unjudged(f) : Bool}:
  (_, remaining) = outcomes
  (_, last_two) = remaining
  (unjudged, _) = last_two
  unjudged

def HeadlessTask.headless_task_unjudged_iff_unread(f):
  task.unjudged(f, TaskBase.task.outcomes(f))
