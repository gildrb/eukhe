import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ./base/session.bend as LS

def AuxFallback.fallback_listed_sound(ks, k, h):
  LS.afh.listed_sound(ks, k, h)
