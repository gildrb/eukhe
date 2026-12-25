import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ./fallback_window_small.bend as PSmall

def AuxFallback.fallback_pass_too_small(p, s, w, need, small):
  PSmall.paf.small(p, s, w, need, small)
