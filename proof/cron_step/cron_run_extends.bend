import Base
import ../../bend/cron.bend as Cr
import ../../laws/cron_step.bend as CronStep

def crx.snoc(evs: List<&2, Cr.Ev>, +s: Cr.S, +e: Cr.Ev) -> {Cr.go(List.append(&2, Cr.Ev, evs, [e]), s) == Cr.step(Cr.go(evs, s), e) : Cr.S}:
  match evs:
    case Nil{}:
      {==}
    case +h <> t:
      crx.snoc(t, Cr.step(s, h), e)

def CronStep.cron_run_extends(evs, e):
  ({==}, crx.snoc(evs, Cr.S.empty(), e))
