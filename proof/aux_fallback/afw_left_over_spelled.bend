import Base
import ../../laws/aux_fallback/wire.bend as AuxFallbackWire
import ./base.bend as LA

def AuxFallbackWire.afw_left_over_spelled(x, fits, c, t):
  LA.pfs.run(x, SCon{c, t}, fits)
