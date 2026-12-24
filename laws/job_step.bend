import Base
import ../bend/job.bend as Jb

def fresh_end(j: Jb.J, x: Jb.J) -> List<&2, Jb.End>:
  match j:
    case Jb.Live{k, d}:
      match x:
        case Jb.Live{a, b}:
          Nil{}
        case Jb.Ended{a, b, e}:
          [e]
    case Jb.Ended{k, d, e}:
      Nil{}

def fed(es: List<&2, Jb.JEv>, +t: Nat, +cap: Maybe<&2, Nat>, j: Jb.J) -> Jb.J:
  match es:
    case Nil{}:
      j
    case e <> rest:
      fed(rest, t, cap, Jb.feed(t, cap, j, e))

def fed_ends(es: List<&2, Jb.JEv>, +t: Nat, +cap: Maybe<&2, Nat>, +j: Jb.J) -> List<&2, Jb.End>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      List.append(&2, Jb.End, Jb.ends.of(j, e), fed_ends(rest, t, cap, Jb.feed(t, cap, j, e)))

law job_ends_of_exact:
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  {Jb.ends.of(j, e) == fresh_end(j, Jb.step(cap, j, e)) : List<&2, Jb.End>}

law job_ended_ignores_events:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +x: Jb.End
  for +es: List<&2, Jb.JEv>
  {fed(es, t, cap, Jb.Ended{k, d, x}) == Jb.Ended{k, d, x} : Jb.J} & {fed_ends(es, t, cap, Jb.Ended{k, d, x}) == Nil{} : List<&2, Jb.End>}

law job_kill_ends_killed:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +es: List<&2, Jb.JEv>
  {fed(Jb.Kill{} <> es, t, cap, Jb.Live{k, d}) == Jb.Ended{k, d, Jb.Killed{}} : Jb.J} & {fed_ends(Jb.Kill{} <> es, t, cap, Jb.Live{k, d}) == [Jb.Killed{}] : List<&2, Jb.End>}

law job_exit_ends_exited:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +c: Jb.Code
  for +es: List<&2, Jb.JEv>
  {fed(Jb.Quit{c} <> es, t, cap, Jb.Live{k, d}) == Jb.Ended{k, d, Jb.Exited{c}} : Jb.J} & {fed_ends(Jb.Quit{c} <> es, t, cap, Jb.Live{k, d}) == [Jb.Exited{c}] : List<&2, Jb.End>}

law job_tick_changes_nothing:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +es: List<&2, Jb.JEv>
  {fed(Jb.Tick{} <> es, t, cap, j) == fed(es, t, cap, j) : Jb.J} & {fed_ends(Jb.Tick{} <> es, t, cap, j) == fed_ends(es, t, cap, j) : List<&2, Jb.End>}

law job_out_stays_live:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  exs a: Nat
  exs b: Nat
  {Jb.feed(t, cap, Jb.Live{k, d}, Jb.Out{n}) == Jb.Live{a, b} : Jb.J} & {Nat.is_le(k, a) == True{} : Bool} & {Nat.is_le(d, b) == True{} : Bool} & {Jb.ends.of(Jb.Live{k, d}, Jb.Out{n}) == Nil{} : List<&2, Jb.End>}

law job_optout_keeps_output:
  for +t: Nat
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for fits: {Nat.is_le(Nat.add(Nat.add(k, d), n), t) == True{} : Bool}
  {Jb.feed(t, None{}, Jb.Live{k, d}, Jb.Out{n}) == Jb.Live{Nat.add(k, n), d} : Jb.J}

law job_step_out_counts:
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  {Jb.J.total(Jb.step(cap, Jb.Live{k, d}, Jb.Out{n})) == Nat.add(Nat.add(k, d), n) : Nat}

law job_step_out_fits:
  for +c: Nat
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for fits: {Nat.is_le(Nat.add(k, n), c) == True{} : Bool}
  {Jb.J.kept(Jb.step(Some{c}, Jb.Live{k, d}, Jb.Out{n})) == Nat.add(k, n) : Nat}

law job_step_out_fills:
  for +c: Nat
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for below: {Nat.is_le(k, c) == True{} : Bool}
  for over: {Nat.is_lt(c, Nat.add(k, n)) == True{} : Bool}
  {Jb.J.kept(Jb.step(Some{c}, Jb.Live{k, d}, Jb.Out{n})) == c : Nat}

law job_step_out_full:
  for +c: Nat
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for full: {Nat.is_le(c, k) == True{} : Bool}
  {Jb.J.kept(Jb.step(Some{c}, Jb.Live{k, d}, Jb.Out{n})) == k : Nat}

law job_feed_past_bound:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for past: {Nat.is_lt(t, Nat.add(k, d)) == True{} : Bool}
  {Jb.feed(t, cap, Jb.Live{k, d}, Jb.Out{n}) == Jb.Live{k, d} : Jb.J}

law job_ticks_counts:
  for +xs: List<&2, Jb.JEv>
  for +ys: List<&2, Jb.JEv>
  for n: Nat
  for c: Jb.Code
  {Jb.ticks(List.append(&2, Jb.JEv, xs, ys)) == Nat.add(Jb.ticks(xs), Jb.ticks(ys)) : Nat} & {Jb.ticks([Jb.Tick{}]) == 1n : Nat} & {Jb.ticks([Jb.Out{n}]) == 0n : Nat} & {Jb.ticks([Jb.Quit{c}]) == 0n : Nat} & {Jb.ticks([Jb.Kill{}]) == 0n : Nat}

law job_elem_finds_member:
  for +xs: List<&2, Nat>
  for +x: Nat
  for ys: List<&2, Nat>
  {Jb.elem(List.append(&2, Nat, xs, x <> ys), x) == True{} : Bool}

law job_elem_only_members:
  for +ys: List<&2, Nat>
  for +x: Nat
  for found: {Jb.elem(ys, x) == True{} : Bool}
  exs xs: List<&2, Nat>
  exs zs: List<&2, Nat>
  {ys == List.append(&2, Nat, xs, x <> zs) : List<&2, Nat>}

law job_running_in_each:
  for +js: List<&2, Jb.Slot>
  for +ks: List<&2, Jb.Slot>
  for +keep: List<&2, Nat>
  for +i: Nat
  {Jb.running_in(List.append(&2, Jb.Slot, js, ks), keep) == Bool.and(Jb.running_in(js, keep), Jb.running_in(ks, keep)) : Bool} & {Jb.running_in(Nil{}, keep) == True{} : Bool} & {Jb.running_in([Jb.Slot{i, False{}}], keep) == True{} : Bool} & {Jb.running_in([Jb.Slot{i, True{}}], keep) == Jb.elem(keep, i) : Bool}

law job_kept_each:
  for +js: List<&2, Jb.Slot>
  for +ks: List<&2, Jb.Slot>
  for +js2: List<&2, Jb.Slot>
  for +ks2: List<&2, Jb.Slot>
  for +keep: List<&2, Nat>
  for +s: Jb.Slot
  for same: {List.length(&2, Jb.Slot, js) == List.length(&2, Jb.Slot, ks) : Nat}
  {Jb.kept(List.append(&2, Jb.Slot, js, js2), List.append(&2, Jb.Slot, ks, ks2), keep) == Bool.and(Jb.kept(js, ks, keep), Jb.kept(js2, ks2, keep)) : Bool} & {Jb.kept(Nil{}, s <> ks, keep) == False{} : Bool} & {Jb.kept(s <> js, Nil{}, keep) == False{} : Bool} & {Jb.kept(js, js, keep) == True{} : Bool}

law job_kept_held_same:
  for +i: Nat
  for +r: Bool
  for +s: Jb.Slot
  for +keep: List<&2, Nat>
  for held: {Jb.elem(keep, i) == True{} : Bool}
  for ok: {Jb.kept([Jb.Slot{i, r}], [s], keep) == True{} : Bool}
  {s == Jb.Slot{i, r} : Jb.Slot}

law job_kept_unheld_free:
  for +i: Nat
  for +r: Bool
  for +s: Jb.Slot
  for +keep: List<&2, Nat>
  for free: {Jb.elem(keep, i) == False{} : Bool}
  {Jb.kept([Jb.Slot{i, r}], [s], keep) == True{} : Bool}

law job_step_out_live:
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  {Jb.J.done(Jb.step(cap, Jb.Live{k, d}, Jb.Out{n})) == False{} : Bool}

def done_spec(j: Jb.J) -> Bool:
  match j:
    case Jb.Live{k, d}:
      False{}
    case Jb.Ended{k, d, e}:
      True{}

def dropped_spec(j: Jb.J) -> Nat:
  match j:
    case Jb.Live{k, d}:
      d
    case Jb.Ended{k, d, e}:
      d

def kept_spec(j: Jb.J) -> Nat:
  match j:
    case Jb.Live{k, d}:
      k
    case Jb.Ended{k, d, e}:
      k

law job_terms_exact:
  for +j: Jb.J
  {Jb.J.kept(j) == kept_spec(j) : Nat} & {Jb.J.dropped(j) == dropped_spec(j) : Nat} & {Jb.J.total(j) == Nat.add(kept_spec(j), dropped_spec(j)) : Nat} & {Jb.J.done(j) == done_spec(j) : Bool}

law job_runs_are_steps:
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  for +es: List<&2, Jb.JEv>
  {Jb.go(Nil{}, cap, j) == j : Jb.J} & {Jb.go(e <> es, cap, j) == Jb.go(es, cap, Jb.step(cap, j, e)) : Jb.J} & {Jb.ends.go(Nil{}, cap, j) == Nil{} : List<&2, Jb.End>} & {Jb.ends.go(e <> es, cap, j) == List.append(&2, Jb.End, Jb.ends.of(j, e), Jb.ends.go(es, cap, Jb.step(cap, j, e))) : List<&2, Jb.End>} & {Jb.run(cap, es) == Jb.go(es, cap, Jb.Live{0n, 0n}) : Jb.J} & {Jb.ends(cap, es) == Jb.ends.go(es, cap, Jb.Live{0n, 0n}) : List<&2, Jb.End>}
