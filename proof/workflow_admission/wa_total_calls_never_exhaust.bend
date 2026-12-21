# eukhe: proof of WA3 for any number of fresh ordinals, not a bound.

import Base
import ../../bend/workflow.bend as W
import ../../bend/workflow_admission.bend as A
import ../../laws/workflow_admission.bend as Laws
import ./wa_uncached_call_spawns.bend as Spawn

def Laws.wa_total_calls_never_exhaust(keys):
  match keys:
    case Nil{}:
      {==}
    case key <> +rest:
      %Equal.sym(W.Admit, A.admit(None{}, key, []), W.Spawn{}, Laws.wa_uncached_call_spawns(key, [], {==})) : {Nat.add(Laws.wa_spawn_count(_), Laws.wa_fresh_calls(rest)) == 1n+List.length(&2, Nat, rest) : Nat}
      %Laws.wa_total_calls_never_exhaust(rest) : {1n+Laws.wa_fresh_calls(rest) == 1n+_ : Nat}
      {==}
