import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ../base/logic/bool.bend as LLogicBool
import ./base/session.bend as LS

def AuxFallback.fallback_notice_once(ps):
  LLogicBool.and_l(AuxFallback.afh_nodup(Af.notes(Af.run(ps))), LS.afh.disj(Af.notes(Af.run(ps)), Nil{}), LS.afh.inv(ps, Nil{}))
