import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ./base/session.bend as LS

def AuxFallback.fallback_session_history(ps, x):
  ({==}, Equal.trans(List<&2, Af.Ev>, Af.go(List.append(&2, Af.Pass, ps, [x]), Nil{}), List.append(&2, Af.Ev, Af.go(ps, Nil{}), Af.go([x], LS.afh.aft(ps, Nil{}))), List.append(&2, Af.Ev, Af.run(ps), AuxFallback.afh_events(Af.decide(x), AuxFallback.afh_fallen(ps))), LS.afh.go_app(ps, [x], Nil{}), Equal.cong(List<&2, Af.Ev>, List<&2, Af.Ev>, z => List.append(&2, Af.Ev, Af.run(ps), z), Af.go([x], LS.afh.aft(ps, Nil{})), AuxFallback.afh_events(Af.decide(x), AuxFallback.afh_fallen(ps)), LS.afh.last(Af.decide(x), ps))))
