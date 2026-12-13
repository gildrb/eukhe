# eukhe: the proof of LAW headless_task_zero_only_when_finished
#
# PROOF: project the zero result from the shared case analysis.

import Base
import ../../bend/headless_exit.bend as Hx
import ../../bend/headless_task.bend as Ht
import ../../spec/durable/headless_task.bend as SpT
import ../../laws/headless_task.bend as HeadlessTask
import ./base.bend as TaskBase

def task.zero(+f: Ht.Facts, outcomes: TaskBase.task.Outcomes(f)) -> {Nat.is_eq(SpT.code_of(Ht.decide(f)), 0n) == Bool.and(Nat.is_eq(Hx.code(SpT.cause_of(f)), 0n), Bool.and(Bool.not(SpT.unfinished(f)), Bool.and(Bool.not(SpT.unjudged(f)), Bool.not(SpT.asks(f))))) : Bool}:
  (_, remaining) = outcomes
  (_, last_two) = remaining
  (_, zero) = last_two
  zero

def HeadlessTask.headless_task_zero_only_when_finished(f):
  task.zero(f, TaskBase.task.outcomes(f))
