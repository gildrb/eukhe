# eukhe: proof that every accepted prefix has the no-pool spelling.

import Base
import ../../bend/wire.bend as Wr
import ../../laws/workflow_admission.bend as Laws
import ./base.bend as P

def Laws.wa_reader_exact(input):
  P.exact.go(input, Wr.get_nat(input), {==})
