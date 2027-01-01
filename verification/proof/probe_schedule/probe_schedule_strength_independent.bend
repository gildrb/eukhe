import Base
import ../../laws/probe_schedule.bend as L
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/probe_schedule.bend as P

def passing(certified: Bool, confined: Bool) ->
  {True{} == L.passed_after_strength(St.label.cert(certified, V.label.good(confined))) : Bool}:
  match certified confined:
    case False{} _:
      {==}
    case True{} False{}:
      {==}
    case True{} True{}:
      {==}

def unchanged(+ended: V.Label, now: Nat, gauges: List<&2, St.Gauge>) ->
  {L.passed(ended) == L.passed_after_strength(St.label(ended, now, gauges)) : Bool}:
  match ended:
    case V.Verified{}:
      passing(St.certified(now, gauges), True{})
    case V.Passed{}:
      passing(St.certified(now, gauges), False{})
    case V.Failed{}:
      {==}
    case V.Unverified{}:
      {==}

def L.probe_schedule_strength_independent(ended, refuted, automatic, has_command, attempted, now, gauges):
  %unchanged(ended, now, gauges) : {P.launch(ended, refuted, automatic, has_command, attempted) == L.eligible(_, refuted, automatic, has_command, attempted) : Bool}
  L.probe_schedule_eligible_iff(ended, refuted, automatic, has_command, attempted)
