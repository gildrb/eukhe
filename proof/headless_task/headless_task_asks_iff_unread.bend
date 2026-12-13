# eukhe: the proof of LAW headless_task_asks_iff_unread
#
# PROOF: project the ask result from the shared case analysis.

import Base
import ../../bend/headless_task.bend as Ht
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask
import ./base.bend as TaskBase

def task.ask(+f: Ht.Facts, outcomes: TaskBase.task.Outcomes(f)) -> {SpT.ask_task(Ht.decide(f)) == SpT.asks(f) : Bool}:
  (ask, _) = outcomes
  ask

def HeadlessTask.headless_task_asks_iff_unread(f):
  task.ask(f, TaskBase.task.outcomes(f))
