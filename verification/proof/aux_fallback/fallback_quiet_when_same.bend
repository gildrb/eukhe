import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback

def ppr.fallback_quiet_when_same(p: Nat, ok: Bool, look: Af.Look, need: Nat) -> {Af.decide(Af.Pass{p, Af.Same{}, ok, look, need}) == Af.Session{} : Af.Route}:
  {==}

def AuxFallback.fallback_quiet_when_same(p, ok, look, need):
  ppr.fallback_quiet_when_same(p, ok, look, need)
