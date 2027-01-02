import Base
import ../bend/effect_owner.bend as E
import ../bend/ffi_effect_owner.bend as F

law effect_owner_route_root_local:
  for +parent: Bool
  {E.route(False{}, parent) == E.Local{} : E.Route}

law effect_owner_route_child_parent_relay:
  {E.route(True{}, True{}) == E.Relay{} : E.Route}

law effect_owner_route_child_orphan_refused:
  {E.route(True{}, False{}) == E.Refuse{} : E.Route}

law effect_owner_admit_wrong_root_refused:
  for +run_ok: Bool
  for +origin_is_root: Bool
  for +has_agent: Bool
  for +agent_id: Nat
  for +root: Nat
  for +origin: Nat
  for +key: Nat
  for +run: Nat
  for +exists: Bool
  for +same_identity: Bool
  for +existing_id: Nat
  for +count: Nat
  {E.admit(False{}, run_ok, origin_is_root, has_agent, agent_id, root, origin, key, run, exists, same_identity, existing_id, count) == E.Refused{0n} : E.Outcome}

law effect_owner_admit_zero_run_refused:
  for +origin_is_root: Bool
  for +has_agent: Bool
  for +agent_id: Nat
  for +root: Nat
  for +origin: Nat
  for +key: Nat
  for +exists: Bool
  for +same_identity: Bool
  for +existing_id: Nat
  for +count: Nat
  {E.admit(True{}, False{}, origin_is_root, has_agent, agent_id, root, origin, key, 0n, exists, same_identity, existing_id, count) == E.Refused{1n} : E.Outcome}

law effect_owner_root_forbids_agent:
  for +agent_id: Nat
  for +root: Nat
  for +key: Nat
  for +run: Nat
  for +exists: Bool
  for +same_identity: Bool
  for +existing_id: Nat
  for +count: Nat
  {E.admit(True{}, True{}, True{}, True{}, agent_id, root, root, key, run, exists, same_identity, existing_id, count) == E.Refused{2n} : E.Outcome}

law effect_owner_child_requires_agent:
  for +agent_id: Nat
  for +root: Nat
  for +key: Nat
  for +run: Nat
  for +exists: Bool
  for +same_identity: Bool
  for +existing_id: Nat
  for +count: Nat
  {E.admit(True{}, True{}, False{}, False{}, agent_id, root, root, key, run, exists, same_identity, existing_id, count) == E.Refused{2n} : E.Outcome}

law effect_owner_admit_new_identity:
  for +agent_id: Nat
  for +root: Nat
  for +origin: Nat
  for +key: Nat
  for +run: Nat
  for +count: Nat
  {E.admit(True{}, True{}, False{}, True{}, agent_id, root, origin, key, run, False{}, False{}, 0n, count) == E.New{1n+count, E.Entry{root, origin, E.Named{agent_id}, key, run}} : E.Outcome}

law effect_owner_admit_known_same_identity:
  for +agent_id: Nat
  for +root: Nat
  for +origin: Nat
  for +key: Nat
  for +run: Nat
  for +existing_id: Nat
  for +count: Nat
  {E.admit(True{}, True{}, False{}, True{}, agent_id, root, origin, key, run, True{}, True{}, existing_id, count) == E.Known{existing_id} : E.Outcome}

law effect_owner_admit_duplicate_identity_refused:
  for +agent_id: Nat
  for +root: Nat
  for +origin: Nat
  for +key: Nat
  for +run: Nat
  for +existing_id: Nat
  for +count: Nat
  {E.admit(True{}, True{}, False{}, True{}, agent_id, root, origin, key, run, True{}, False{}, existing_id, count) == E.Refused{3n} : E.Outcome}

law effect_owner_apply_new_appends:
  for +es: List<&2, E.Entry>
  for +id: Nat
  for +entry: E.Entry
  {E.apply(es, E.New{id, entry}) == List.append(&2, E.Entry, es, [entry]) : List<&2, E.Entry>}

law effect_owner_apply_known_keeps:
  for +es: List<&2, E.Entry>
  for +id: Nat
  {E.apply(es, E.Known{id}) == es : List<&2, E.Entry>}

law effect_owner_apply_refused_keeps:
  for +es: List<&2, E.Entry>
  for +why: Nat
  {E.apply(es, E.Refused{why}) == es : List<&2, E.Entry>}

law effect_owner_entry_smoke:
  {[F.ffi("0,0,1,"), F.ffi("0,1,1,"), F.ffi("0,1,0,")] == ["0,", "1,", "2,"] : List<&2, String>}
