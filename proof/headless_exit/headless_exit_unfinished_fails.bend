import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit
import ./base.bend as LAHeadlessExit

def HeadlessExit.headless_exit_unfinished_fails(cf, w, r, c, ba):
  LAHeadlessExit.hx.facts_fail(cf, w, r, Hx.PUnfinished{}, c, ba, LAHeadlessExit.hx.run_fails(r, Hx.PUnfinished{}, c, ba, {==}))
