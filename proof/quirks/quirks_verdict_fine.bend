import Base
import ../../laws/quirks.bend as Quirks
import ./base/verdicts.bend as QV

def Quirks.quirks_verdict_fine(known, rs, i, j, r, s, at, fine, later, after):
  QV.qv.fine(rs, known, 0n, i, j, r, s, at, fine, later, after)
