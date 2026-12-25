import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit
import ./base.bend as LAHeadlessExit

def HeadlessExit.headless_exit_slash_failed_fails(cf, w, r, c, ba):
  LAHeadlessExit.hx.facts_fail(cf, w, r, Hx.PSlashFailed{}, c, ba, LAHeadlessExit.hx.run_fails(r, Hx.PSlashFailed{}, c, ba, {==}))
