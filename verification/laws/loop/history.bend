import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ./entry.bend as LoopEntry

law loop_unattended_resends_same:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for u: {S.unattended(h) == True{} : Bool}
  S.TextsAre(S.acts(h, s), S.body(s))

law loop_count_bounds:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for +n: Nat
  for hl: {S.left(s) == Some{n} : Maybe<&2, Nat>}
  for u: {S.unattended(h) == True{} : Bool}
  {Nat.is_le(S.submits(S.acts(h, s)), n) == True{} : Bool}

law loop_failing_run_ends:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for u: {S.unattended(h) == True{} : Bool}
  for nr: {S.none_ran(h) == True{} : Bool}
  {Nat.is_le(S.submits(S.acts(h, s)), Nat.sub(3n, S.fails(s))) == True{} : Bool}

law loop_abort_holds:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for u: {S.unattended(h) == True{} : Bool}
  {S.none_starts(S.acts(Lp.Abort{} <> h, s)) == True{} : Bool}

def lp_control_step(+s: Lp.St, +e: Lp.Ev, +t: Lp.St, +a: Lp.Act) -> Type:
  {Lp.step(s, e) == (t, a) : Lp.St & Lp.Act} & LoopEntry.lp_entry_step(s, e, t, a)

def lp_rest_suffix(h: List<&2, Lp.Ev>, +s: Lp.St) -> Type:
  match h:
    case Nil{}:
      Unit
    case Con{e, t}:
      lp_control_step(s, e, s, Lp.Rest{}) & lp_rest_suffix(t, s)

def lp_stop_trace(+s: Lp.St, h: List<&2, Lp.Ev>) -> Type:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      +ended = {Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x} : Lp.St}
      lp_control_step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Stop{}, ended, Lp.Report{Lp.Stopped{}}) & lp_rest_suffix(h, ended)

def lp_paused_suffix(h: List<&2, Lp.Ev>, +s: Lp.St) -> Type:
  match h:
    case Nil{}:
      Unit
    case Con{Lp.Stop{}, t}:
      lp_stop_trace(s, t)
    case Con{e, t}:
      lp_control_step(s, e, s, Lp.Rest{}) & lp_paused_suffix(t, s)

def lp_abort_trace(+s: Lp.St, h: List<&2, Lp.Ev>) -> Type:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      +paused = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
      lp_control_step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Abort{}, paused, Lp.Rest{}) & lp_paused_suffix(h, paused)

def lp_control_trace(live: Bool, +s: Lp.St, +h: List<&2, Lp.Ev>) -> Type:
  match live:
    case True{}:
      ({S.no_enter(h) == True{} : Bool} -> lp_stop_trace(s, h)) &
      ({S.unattended(h) == True{} : Bool} -> lp_abort_trace(s, h))
    case False{}:
      ({S.no_enter(h) == True{} : Bool} -> lp_rest_suffix(Lp.Stop{} <> h, s)) &
      ({S.unattended(h) == True{} : Bool} -> lp_rest_suffix(Lp.Abort{} <> h, s))

law loop_stopped_suffix:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  lp_control_trace(S.is_on(S.phase(s)), s, h)

law loop_off_stays_off:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  for ne: {S.no_enter(h) == True{} : Bool}
  {(S.after(h, s), S.all_rest(S.acts(h, s))) == (s, True{}) : Lp.St & Bool}

law loop_reports_once:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for ne: {S.no_enter(h) == True{} : Bool}
  {Nat.is_le(S.reports(S.acts(h, s)), 1n) == True{} : Bool}

law loop_keeps_condition:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for ne: {S.no_enter(h) == True{} : Bool}
  {S.cond(S.after(h, s)) == S.cond(s) : Lp.Cond}

law loop_keeps_deadline:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for ne: {S.no_enter(h) == True{} : Bool}
  {S.deadline(S.after(h, s)) == S.deadline(s) : Maybe<&2, Nat>}

law loop_count_conserved:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for +n: Nat
  for hl: {S.left(s) == Some{n} : Maybe<&2, Nat>}
  for ne: {S.no_enter(h) == True{} : Bool}
  {S.left(S.after(h, s)) == Some{Nat.sub(n, S.submits(S.acts(h, s)))} : Maybe<&2, Nat>}

law loop_uncounted_stays:
  for +s: Lp.St
  for +h: List<&2, Lp.Ev>
  for hl: {S.left(s) == None{} : Maybe<&2, Nat>}
  for ne: {S.no_enter(h) == True{} : Bool}
  {S.left(S.after(h, s)) == None{} : Maybe<&2, Nat>}

law loop_example:
  {S.acts([Lp.Enter{Lp.Count{1n}, Lp.Until{"test -f done"}, Some{"fix it"}, 5n}, Lp.Settled{1n, Lp.Ran{}, False{}, 6n, True{}}, Lp.Judged{1n, Lp.Exited{1n}, False{}, 7n, True{}}, Lp.Restart{}, Lp.Settled{2n, Lp.Ran{}, False{}, 8n, True{}}, Lp.Judged{2n, Lp.Exited{0n}, False{}, 9n, True{}}, Lp.Settled{2n, Lp.Ran{}, False{}, 10n, True{}}], Lp.St{Lp.Off{}, 0n, None{}, None{}, Lp.NoCond{}, "", 0n, Lp.NoCheck{}}) == [Lp.Submit{1n, "fix it"}, Lp.Judge{1n}, Lp.Submit{2n, "fix it"}, Lp.Resume{2n, "fix it"}, Lp.Judge{2n}, Lp.Report{Lp.Satisfied{}}, Lp.Rest{}] : List<&2, Lp.Act>}

