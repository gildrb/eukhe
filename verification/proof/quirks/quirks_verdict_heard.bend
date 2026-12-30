import Base
import ../../laws/quirks.bend as Quirks
import ./base/verdicts.bend as QV

def Quirks.quirks_verdict_heard(known, rs, i, r, at):
  QV.qv.heard(rs, known, 0n, i, r, at)
