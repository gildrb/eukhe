import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit
import ./base.bend as LAHeadlessExit

def HeadlessExit.headless_exit_compaction_failed_fails(cf, w, r, p, ba):
  LAHeadlessExit.hx.facts_fail(cf, w, r, p, True{}, ba, LAHeadlessExit.hx.run_fails(r, p, True{}, ba, LAHeadlessExit.hx.comp_fails(p, ba)))
