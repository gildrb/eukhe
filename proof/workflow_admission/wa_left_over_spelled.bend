# eukhe: proof that any suffix, including an old pool, is rejected.

import Base
import ../../laws/workflow_admission.bend as Laws
import ./base.bend as P

def Laws.wa_left_over_spelled(q, c, rest, fits):
  P.entry.spelled(q, SCon{c, rest}, fits)
