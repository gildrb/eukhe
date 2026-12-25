import Base
import ../../laws/orphan.bend as Orphan
import ./base.bend as LA

def Orphan.orphan_ffi_left_over_spelled(q, fits, c, t):
  LA.oe.run(q, SCon{c, t}, fits)
