# eukhe: proof that the no-pool request grammar reads back exactly.

import Base
import ../../laws/workflow_admission.bend as Laws
import ./base.bend as P

def Laws.wa_reads_spelled_request(q, rest, fits):
  P.read.spelled(q, rest, fits)
