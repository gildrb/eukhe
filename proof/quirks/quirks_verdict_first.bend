import Base
import ../../laws/quirks.bend as Quirks
import ./base/verdicts.bend as QV

def Quirks.quirks_verdict_first(known, rs, i, j, k, r, s, at, clash, mid, after, before):
  QV.qv.first(rs, known, 0n, i, k, r, s, j, at, clash, mid, after, before)
