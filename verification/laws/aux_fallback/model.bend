import Base
import ../../bend/aux_fallback.bend as Af

law fallback_is_reported:
  for ps: List<&2, Af.Pass>
  for +k: Af.Key
  for h: {Af.listed(Af.subs(Af.run(ps)), k) == True{} : Bool}
  {Af.listed(Af.notes(Af.run(ps)), k) == True{} : Bool}

law fallback_quiet_when_routed:
  for ps: List<&2, Af.Pass>
  for +k: Af.Key
  for h: {Af.listed(Af.notes(Af.run(ps)), k) == True{} : Bool}
  {Af.listed(Af.subs(Af.run(ps)), k) == True{} : Bool}

law fallback_quiet_when_unset:
  for p: Nat
  for ok: Bool
  for look: Af.Look
  for need: Nat
  {Af.decide(Af.Pass{p, Af.Unset{}, ok, look, need}) == Af.Session{} : Af.Route}

law fallback_quiet_when_same:
  for p: Nat
  for ok: Bool
  for look: Af.Look
  for need: Nat
  {Af.decide(Af.Pass{p, Af.Same{}, ok, look, need}) == Af.Session{} : Af.Route}

law fallback_pass_refused:
  for p: Nat
  for s: Nat
  for look: Af.Look
  for r: Nat
  for need: Nat
  {(Af.decide(Af.Pass{p, Af.Other{s}, False{}, look, need}), Af.decide(Af.Pass{p, Af.Other{s}, True{}, Af.Miss{r}, need})) == (Af.Fallback{Af.K{p, s, 0n}}, Af.Fallback{Af.K{p, s, r}}) : Af.Route & Af.Route}

law fallback_pass_runs:
  for p: Nat
  for s: Nat
  for +w: Nat
  for +need: Nat
  for fit: {Bool.or(Nat.is_eq(w, 0n), Nat.is_le(need, w)) == True{} : Bool}
  {Af.decide(Af.Pass{p, Af.Other{s}, True{}, Af.Hit{w}, need}) == Af.Routed{} : Af.Route}

law fallback_pass_too_small:
  for p: Nat
  for s: Nat
  for +w: Nat
  for +need: Nat
  for small: {Nat.is_lt(1n+w, need) == True{} : Bool}
  {Af.decide(Af.Pass{p, Af.Other{s}, True{}, Af.Hit{1n+w}, need}) == Af.Fallback{Af.K{p, s, 5n}} : Af.Route}

law fallback_known_needs_no_lookup:
  for r: Af.Route
  for look: Af.Look
  for need: Nat
  {Af.settle(Af.Known{r}, look, need) == r : Af.Route}

law fallback_gate_other:
  for p: Nat
  for s: Nat
  {(Af.gate(p, Af.Other{s}, True{}), Af.gate(p, Af.Other{s}, False{})) == (Af.Lookup{p, s}, Af.Known{Af.Fallback{Af.K{p, s, 0n}}}) : Af.Gate & Af.Gate}

law fallback_gate_session:
  for p: Nat
  for ok: Bool
  {(Af.gate(p, Af.Unset{}, ok), Af.gate(p, Af.Same{}, ok)) == (Af.Known{Af.Session{}}, Af.Known{Af.Session{}}) : Af.Gate & Af.Gate}

law fallback_miss_keeps_reason:
  for p: Nat
  for s: Nat
  for r: Nat
  for need: Nat
  {Af.settle(Af.Lookup{p, s}, Af.Miss{r}, need) == Af.Fallback{Af.K{p, s, r}} : Af.Route}

law fallback_window_fits:
  for p: Nat
  for s: Nat
  for +w: Nat
  for +need: Nat
  for fit: {Bool.or(Nat.is_eq(w, 0n), Nat.is_le(need, w)) == True{} : Bool}
  {Af.settle(Af.Lookup{p, s}, Af.Hit{w}, need) == Af.Routed{} : Af.Route}

law fallback_window_small:
  for p: Nat
  for s: Nat
  for +w: Nat
  for +need: Nat
  for small: {Nat.is_lt(1n+w, need) == True{} : Bool}
  {Af.settle(Af.Lookup{p, s}, Af.Hit{1n+w}, need) == Af.Fallback{Af.K{p, s, 5n}} : Af.Route}

law fallback_pass_events:
  for r: Af.Route
  for +sh: List<&2, Af.Key>
  for t: List<&2, Af.Ev>
  {Af.put(r, sh, t) == List.append(&2, Af.Ev, Af.put(r, sh, Nil{}), t) : List<&2, Af.Ev>}

law fallback_listed_complete:
  for a: List<&2, Af.Key>
  for +k: Af.Key
  for b: List<&2, Af.Key>
  {Af.listed(List.append(&2, Af.Key, a, k <> b), k) == True{} : Bool}

law fallback_listed_sound:
  for +ks: List<&2, Af.Key>
  for +k: Af.Key
  for h: {Af.listed(ks, k) == True{} : Bool}
  exs a: List<&2, Af.Key>
  exs b: List<&2, Af.Key>
  {ks == List.append(&2, Af.Key, a, k <> b) : List<&2, Af.Key>}

law fallback_event_keys:
  for +es: List<&2, Af.Ev>
  for +fs: List<&2, Af.Ev>
  for +k: Af.Key
  {Af.subs(List.append(&2, Af.Ev, es, fs)) == List.append(&2, Af.Key, Af.subs(es), Af.subs(fs)) : List<&2, Af.Key>} & ({Af.notes(List.append(&2, Af.Ev, es, fs)) == List.append(&2, Af.Key, Af.notes(es), Af.notes(fs)) : List<&2, Af.Key>} & {(Af.subs([Af.Stay{}, Af.Went{}]), (Af.subs([Af.Sub{k}]), (Af.subs([Af.Note{k}]), (Af.notes([Af.Stay{}, Af.Went{}, Af.Sub{k}]), Af.notes([Af.Note{k}]))))) == (Nil{}, ([k], (Nil{}, (Nil{}, [k])))) : List<&2, Af.Key> & (List<&2, Af.Key> & (List<&2, Af.Key> & (List<&2, Af.Key> & List<&2, Af.Key>)))})

def afh_fell(r: Af.Route, ks: List<&2, Af.Key>) -> List<&2, Af.Key>:
  match r:
    case Af.Session{}:
      ks
    case Af.Routed{}:
      ks
    case Af.Fallback{k}:
      k <> ks

def afh_fallen(ps: List<&2, Af.Pass>) -> List<&2, Af.Key>:
  match ps:
    case Nil{}:
      Nil{}
    case x <> t:
      afh_fell(Af.decide(x), afh_fallen(t))

def afh_notice(seen: Bool, k: Af.Key) -> List<&2, Af.Ev>:
  match seen:
    case True{}:
      Nil{}
    case False{}:
      [Af.Note{k}]

def afh_events(r: Af.Route, ks: List<&2, Af.Key>) -> List<&2, Af.Ev>:
  match r:
    case Af.Session{}:
      [Af.Stay{}]
    case Af.Routed{}:
      [Af.Went{}]
    case Af.Fallback{+k}:
      Af.Sub{k} <> afh_notice(Af.listed(ks, k), k)

law fallback_session_history:
  for +ps: List<&2, Af.Pass>
  for +x: Af.Pass
  {Af.run(Nil{}) == Nil{} : List<&2, Af.Ev>} & {Af.run(List.append(&2, Af.Pass, ps, [x])) == List.append(&2, Af.Ev, Af.run(ps), afh_events(Af.decide(x), afh_fallen(ps))) : List<&2, Af.Ev>}

def afh_nodup(ks: List<&2, Af.Key>) -> Bool:
  match ks:
    case Nil{}:
      True{}
    case k <> +t:
      Bool.and(Bool.not(Af.listed(t, k)), afh_nodup(t))

law fallback_notice_once:
  for +ps: List<&2, Af.Pass>
  {afh_nodup(Af.notes(Af.run(ps))) == True{} : Bool}
