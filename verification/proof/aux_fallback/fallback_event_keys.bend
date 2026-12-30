import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ./base/session.bend as LS

def AuxFallback.fallback_event_keys(es, fs, k):
  (LS.afh.subs_app(es, fs), (LS.afh.notes_app(es, fs), {==}))
