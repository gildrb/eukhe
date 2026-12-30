import Base
import ../../laws/quirks.bend as Quirks
import ./base.bend as QP

def Quirks.quirks_verdicts_count(known, rs):
  QP.qp.len(rs, known, 0n)
