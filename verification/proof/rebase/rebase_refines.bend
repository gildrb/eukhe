import Base
import ../../laws/rebase.bend as Rebase
import ./base/refines.bend as LRR

def Rebase.rebase_refines(b, h, es):
  LRR.rr.refines(b, h, es)
