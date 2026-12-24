import Base
import ../../laws/headless_settle.bend as HeadlessSettle
import ./base.bend as LAHeadlessSettle

def HeadlessSettle.headless_settle_busy_never_done(j, k, c, w, x, u, l):
  LAHeadlessSettle.hs.stays(l)
