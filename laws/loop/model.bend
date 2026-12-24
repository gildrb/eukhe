import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../base.bend as LawsBase

law loop_verdict_table:
  for k: Nat
  for h126: {Nat.is_eq(1n+k, 126n) == False{} : Bool}
  for h127: {Nat.is_eq(1n+k, 127n) == False{} : Bool}
  {Lp.judge(True{}, Lp.Exited{0n}) == Lp.Confirmed{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.Exited{1n+k}) == Lp.Refuted{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.Exited{0n}) == Lp.Refuted{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.Exited{1n+k}) == Lp.Confirmed{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.Exited{126n}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.Exited{126n}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.Exited{127n}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.Exited{127n}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.NoStatus{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.NoStatus{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.TimedOut{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.TimedOut{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.SpawnFailed{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.SpawnFailed{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(True{}, Lp.Cancelled{}) == Lp.Unjudged{} : Lp.Verdict} &
  {Lp.judge(False{}, Lp.Cancelled{}) == Lp.Unjudged{} : Lp.Verdict}

law loop_said_table:
  for k: Nat
  for u: Bool
  for m: Bool
  {Lp.said(True{}, Lp.Ruled{True{}}) == Lp.Confirmed{} : Lp.Verdict} &
  {Lp.said(True{}, Lp.Ruled{False{}}) == Lp.Refuted{} : Lp.Verdict} &
  {Lp.said(False{}, Lp.Ruled{True{}}) == Lp.Refuted{} : Lp.Verdict} &
  {Lp.said(False{}, Lp.Ruled{False{}}) == Lp.Confirmed{} : Lp.Verdict} &
  {Lp.said(u, Lp.Unruled{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.said(u, Lp.Exited{k}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.said(u, Lp.NoStatus{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.said(u, Lp.TimedOut{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.said(u, Lp.SpawnFailed{}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.said(u, Lp.Cancelled{}) == Lp.Unjudged{} : Lp.Verdict} &
  {Lp.judge(u, Lp.Ruled{m}) == Lp.Broken{} : Lp.Verdict} &
  {Lp.judge(u, Lp.Unruled{}) == Lp.Broken{} : Lp.Verdict}

law loop_unruled_ends:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for u: Bool
  for t: String
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  {Lp.step(Lp.St{Lp.Judging{}, i, l, d, Lp.Stated{u, t}, b, f, x}, Lp.Judged{i, Lp.Unruled{}, False{}, now, fu}) == (Lp.St{Lp.Ended{Lp.CheckBroke{}}, i, l, d, Lp.Stated{u, t}, b, f, Lp.Check{i, Lp.Unruled{}}}, Lp.Report{Lp.CheckBroke{}}) : Lp.St & Lp.Act}

law loop_command_needs_quote_or_lookup:
  for w: String
  for r: String
  for f: Bool
  {Lp.classify(True{}, w, r, True{}, f) == Lp.Until{w} : Lp.Cond} &
  {Lp.classify(False{}, w, r, True{}, f) == Lp.While{w} : Lp.Cond} &
  {Lp.classify(True{}, w, r, False{}, True{}) == Lp.Until{w} : Lp.Cond} &
  {Lp.classify(False{}, w, r, False{}, True{}) == Lp.While{w} : Lp.Cond}

law loop_words_stay_words:
  for u: Bool
  for w: String
  for r: String
  {Lp.classify(u, w, r, False{}, False{}) == Lp.Stated{u, r} : Lp.Cond}

law loop_settled_turn_is_judged:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for +o: Lp.Out
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, o, False{}, now, fu}), S.phase(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, o, False{}, now, fu}))) == (Lp.Judge{i}, Lp.Judging{}) : Lp.Act & Lp.Phase}

law loop_settled_turn_awaits_its_check:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  {Lp.step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, 0n, x}, Lp.Judge{i}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, 1n+f, x}, Lp.Judge{i}) : Lp.St & Lp.Act}

law loop_satisfied_needs_confirmation:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {S.newly_satisfied(s, e) == True{} : Bool}
  {S.confirms(s, e) == True{} : Bool}

law loop_auto_needs_refutation:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {Bool.and(S.has_cond(S.cond(s)), Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e)))) == True{} : Bool}
  {S.refutes(s, e) == True{} : Bool}

law loop_confirmed_ends:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for fu: Bool
  for h: {S.shows_stop(c, ev) == True{} : Bool}
  {Lp.step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, fu}) == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, c, b, f, Lp.Check{i, ev}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act}

law loop_broken_check_ends:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  for hd: {S.decides(ev) == True{} : Bool}
  for hs: {S.shows_stop(c, ev) == False{} : Bool}
  for hg: {S.shows_go(c, ev) == False{} : Bool}
  {(S.does(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, fu}), S.phase(S.next(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, fu}))) == (Lp.Report{Lp.CheckBroke{}}, Lp.Ended{Lp.CheckBroke{}}) : Lp.Act & Lp.Phase}

law loop_cancelled_check_waits:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  {Lp.step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, Lp.Cancelled{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Rest{}) : Lp.St & Lp.Act}

law loop_enter_first_turn:
  for +s: Lp.St
  for lim: Lp.Limit
  for c: Lp.Cond
  for t: String
  for now: Nat
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  {(S.does(s, Lp.Enter{lim, c, Some{t}, now}), (S.phase(S.next(s, Lp.Enter{lim, c, Some{t}, now})), (S.body(S.next(s, Lp.Enter{lim, c, Some{t}, now})), S.cond(S.next(s, Lp.Enter{lim, c, Some{t}, now}))))) == (Lp.Submit{1n, t}, (Lp.Turn{}, (t, c))) : Lp.Act & (Lp.Phase & (String & Lp.Cond))}

law loop_enter_arms:
  for +s: Lp.St
  for lim: Lp.Limit
  for c: Lp.Cond
  for now: Nat
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  {(S.does(s, Lp.Enter{lim, c, None{}, now}), (S.phase(S.next(s, Lp.Enter{lim, c, None{}, now})), (S.cond(S.next(s, Lp.Enter{lim, c, None{}, now})), S.body(S.next(s, Lp.Enter{lim, c, None{}, now}))))) == (Lp.Rest{}, (Lp.Armed{}, (c, ""))) : Lp.Act & (Lp.Phase & (Lp.Cond & String))}

def lp_cut.at(ok: Bool, t: Nat) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{t}
    case False{}:
      None{}

def lp_cut(+t: Nat) -> Maybe<&2, Nat>:
  lp_cut.at(LawsBase.wire_fits(t), t)

law loop_enter_sets_bounds:
  for +s: Lp.St
  for n: Nat
  for ms: Nat
  for c: Lp.Cond
  for pr: Maybe<&2, String>
  for now: Nat
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  {(S.left(S.next(s, Lp.Enter{Lp.Count{n}, c, pr, now})), S.deadline(S.next(s, Lp.Enter{Lp.Count{n}, c, pr, now}))) == (Some{n}, None{}) : Maybe<&2, Nat> & Maybe<&2, Nat>} &
  {(S.left(S.next(s, Lp.Enter{Lp.Span{ms}, c, pr, now})), S.deadline(S.next(s, Lp.Enter{Lp.Span{ms}, c, pr, now}))) == (None{}, lp_cut(Nat.add(now, ms))) : Maybe<&2, Nat> & Maybe<&2, Nat>} &
  {(S.left(S.next(s, Lp.Enter{Lp.NoLimit{}, c, pr, now})), S.deadline(S.next(s, Lp.Enter{Lp.NoLimit{}, c, pr, now}))) == (None{}, None{}) : Maybe<&2, Nat> & Maybe<&2, Nat>}

law loop_enter_starts_fresh:
  for +s: Lp.St
  for lim: Lp.Limit
  for c: Lp.Cond
  for t: String
  for now: Nat
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  {(S.iter(S.next(s, Lp.Enter{lim, c, Some{t}, now})), (S.fails(S.next(s, Lp.Enter{lim, c, Some{t}, now})), S.last(S.next(s, Lp.Enter{lim, c, Some{t}, now})))) == (1n, (0n, Lp.NoCheck{})) : Nat & (Nat & Lp.Last)} &
  {(S.iter(S.next(s, Lp.Enter{lim, c, None{}, now})), (S.fails(S.next(s, Lp.Enter{lim, c, None{}, now})), S.last(S.next(s, Lp.Enter{lim, c, None{}, now})))) == (0n, (0n, Lp.NoCheck{})) : Nat & (Nat & Lp.Last)}

law loop_enter_ends_running:
  for +s: Lp.St
  for lim: Lp.Limit
  for c: Lp.Cond
  for pr: Maybe<&2, String>
  for now: Nat
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {(S.does(s, Lp.Enter{lim, c, pr, now}), S.phase(S.next(s, Lp.Enter{lim, c, pr, now}))) == (Lp.Report{Lp.Stopped{}}, Lp.Ended{Lp.Stopped{}}) : Lp.Act & Lp.Phase}

law loop_stop_ends:
  for +s: Lp.St
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {(S.does(s, Lp.Stop{}), S.phase(S.next(s, Lp.Stop{}))) == (Lp.Report{Lp.Stopped{}}, Lp.Ended{Lp.Stopped{}}) : Lp.Act & Lp.Phase}

law loop_user_end_keeps:
  for +p: Lp.Phase
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for lim: Lp.Limit
  for c2: Lp.Cond
  for pr: Maybe<&2, String>
  for now: Nat
  for on: {S.is_on(p) == True{} : Bool}
  {Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Enter{lim, c2, pr, now}) == (Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Stop{}) == (Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) : Lp.St & Lp.Act}

law loop_stop_never_starts:
  for +s: Lp.St
  for off: {S.is_on(S.phase(s)) == False{} : Bool}
  {Lp.step(s, Lp.Stop{}) == (s, Lp.Rest{}) : Lp.St & Lp.Act}

law loop_resends_body:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e))) == True{} : Bool}
  {S.does(s, e) == Lp.Submit{1n+S.iter(s), S.body(s)} : Lp.Act}

law loop_prompt_adopted:
  for +s: Lp.St
  for t: String
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {(S.does(s, Lp.Prompt{t}), (S.phase(S.next(s, Lp.Prompt{t})), (S.body(S.next(s, Lp.Prompt{t})), (S.left(S.next(s, Lp.Prompt{t})), S.cond(S.next(s, Lp.Prompt{t})))))) == (Lp.Adopt{1n+S.iter(s)}, (Lp.Turn{}, (t, (S.left(s), S.cond(s))))) : Lp.Act & (Lp.Phase & (String & (Maybe<&2, Nat> & Lp.Cond)))}

law loop_prompt_takes_turn:
  for +p: Lp.Phase
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for t: String
  for on: {S.is_on(p) == True{} : Bool}
  {Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Prompt{t}) == (Lp.St{Lp.Turn{}, 1n+i, l, d, c, t, 0n, x}, Lp.Adopt{1n+i}) : Lp.St & Lp.Act}

law loop_prompt_clears_failures:
  for +s: Lp.St
  for t: String
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {S.fails(S.next(s, Lp.Prompt{t})) == 0n : Nat}

law loop_deadline_bounds:
  for +s: Lp.St
  for +e: Lp.Ev
  for +d: Nat
  for hd: {S.deadline(s) == Some{d} : Maybe<&2, Nat>}
  for hp: {S.past(e, d) == True{} : Bool}
  {S.is_submit(S.does(s, e)) == False{} : Bool}

law loop_good_turn_forgives:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  {S.fails(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, fu})) == 0n : Nat}

law loop_good_turn_starts_over:
  for +i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  {Lp.step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, fu}) == Lp.step(Lp.St{Lp.Turn{}, i, l, d, c, b, 0n, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, fu}) : Lp.St & Lp.Act}

law loop_failed_turn_counts:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}), S.fails(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}))) == (Lp.Judge{i}, 1n+f) : Lp.Act & Nat}

law loop_failed_turn_goes_on:
  for i: Nat
  for n: Nat
  for +dl: Nat
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +now: Nat
  for hf: {Nat.is_lt(f, 2n) == True{} : Bool}
  for hl: {Nat.is_lt(now, dl) == True{} : Bool}
  {Lp.step(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, Some{dl}, Lp.NoCond{}, b, 1n+f, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, Some{1n+n}, None{}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, None{}, Lp.NoCond{}, b, 1n+f, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, Some{dl}, Lp.NoCond{}, b, 1n+f, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, None{}, None{}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, None{}, Lp.NoCond{}, b, 1n+f, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act}

law loop_failed_turn_stops:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for n: Nat
  for +dl: Nat
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +now: Nat
  for hf: {Nat.is_lt(f, 2n) == True{} : Bool}
  for hl: {Nat.is_le(dl, now) == True{} : Bool}
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, False{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, False{}}))) == (Lp.Report{Lp.OutOfBudget{}}, Lp.Ended{Lp.OutOfBudget{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, Some{0n}, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, Some{0n}, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTurns{}}, Lp.Ended{Lp.OutOfTurns{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase}

law loop_unfunded_never_starts:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {S.unfunded(e) == True{} : Bool}
  {S.is_submit(S.does(s, e)) == False{} : Bool}

law loop_tired_gives_up:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for k: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for fu: Bool
  for hg: {S.shows_go(c, ev) == True{} : Bool}
  {(S.does(Lp.St{Lp.Judging{}, i, l, d, c, b, 3n+k, x}, Lp.Judged{i, ev, False{}, now, fu}), S.phase(S.next(Lp.St{Lp.Judging{}, i, l, d, c, b, 3n+k, x}, Lp.Judged{i, ev, False{}, now, fu}))) == (Lp.Report{Lp.TurnsFailed{}}, Lp.Ended{Lp.TurnsFailed{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, 2n+k, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}), S.phase(S.next(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, 2n+k, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}))) == (Lp.Report{Lp.TurnsFailed{}}, Lp.Ended{Lp.TurnsFailed{}}) : Lp.Act & Lp.Phase}

law loop_unfunded_stops:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for hg: {S.shows_go(c, ev) == True{} : Bool}
  for hf: {Nat.is_lt(f, 3n) == True{} : Bool}
  {(S.does(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, False{}}), S.phase(S.next(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, False{}}))) == (Lp.Report{Lp.OutOfBudget{}}, Lp.Ended{Lp.OutOfBudget{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, False{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, False{}}))) == (Lp.Report{Lp.OutOfBudget{}}, Lp.Ended{Lp.OutOfBudget{}}) : Lp.Act & Lp.Phase}

law loop_spent_stops:
  for i: Nat
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for hg: {S.shows_go(c, ev) == True{} : Bool}
  for hf: {Nat.is_lt(f, 3n) == True{} : Bool}
  {(S.does(Lp.St{Lp.Judging{}, i, Some{0n}, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Judging{}, i, Some{0n}, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTurns{}}, Lp.Ended{Lp.OutOfTurns{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, Some{0n}, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, Some{0n}, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTurns{}}, Lp.Ended{Lp.OutOfTurns{}}) : Lp.Act & Lp.Phase}

law loop_late_stops:
  for i: Nat
  for n: Nat
  for +dl: Nat
  for +c: Lp.Cond
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for +now: Nat
  for hg: {S.shows_go(c, ev) == True{} : Bool}
  for hf: {Nat.is_lt(f, 3n) == True{} : Bool}
  for hl: {Nat.is_le(dl, now) == True{} : Bool}
  {(S.does(Lp.St{Lp.Judging{}, i, Some{1n+n}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Judging{}, i, Some{1n+n}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Judging{}, i, None{}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Judging{}, i, None{}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase} &
  {(S.does(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}), S.phase(S.next(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}))) == (Lp.Report{Lp.OutOfTime{}}, Lp.Ended{Lp.OutOfTime{}}) : Lp.Act & Lp.Phase}

law loop_inside_continues:
  for i: Nat
  for n: Nat
  for +dl: Nat
  for +c: Lp.Cond
  for b: String
  for +f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for +now: Nat
  for hg: {S.shows_go(c, ev) == True{} : Bool}
  for hf: {Nat.is_lt(f, 3n) == True{} : Bool}
  for hl: {Nat.is_lt(now, dl) == True{} : Bool}
  {Lp.step(Lp.St{Lp.Judging{}, i, Some{1n+n}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, Some{dl}, c, b, f, Lp.Check{i, ev}}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Judging{}, i, Some{1n+n}, None{}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, None{}, c, b, f, Lp.Check{i, ev}}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Judging{}, i, None{}, Some{dl}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, Some{dl}, c, b, f, Lp.Check{i, ev}}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Judging{}, i, None{}, None{}, c, b, f, x}, Lp.Judged{i, ev, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, None{}, c, b, f, Lp.Check{i, ev}}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, Some{1n+n}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, Some{dl}, Lp.NoCond{}, b, 0n, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, Some{1n+n}, None{}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, Some{n}, None{}, Lp.NoCond{}, b, 0n, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, None{}, Some{dl}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, Some{dl}, Lp.NoCond{}, b, 0n, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Turn{}, i, None{}, None{}, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, None{}, Lp.NoCond{}, b, 0n, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act}

law loop_only_interrupt_pauses:
  for +s: Lp.St
  for +e: Lp.Ev
  for np: {S.is_paused(S.phase(s)) == False{} : Bool}
  {S.is_paused(S.phase(S.next(s, e))) == Bool.and(S.is_abort(e), S.is_on(S.phase(s))) : Bool}

law loop_failed_turn_never_waits:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  {(S.moves_on(S.phase(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu})), S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu})), S.fails(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}))) == (True{}, 1n+f) : Bool & Nat}

law loop_abort_pauses:
  for +s: Lp.St
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {(S.does(s, Lp.Abort{}), (S.phase(S.next(s, Lp.Abort{})), (S.iter(S.next(s, Lp.Abort{})), (S.left(S.next(s, Lp.Abort{})), (S.deadline(S.next(s, Lp.Abort{})), (S.cond(S.next(s, Lp.Abort{})), S.last(S.next(s, Lp.Abort{})))))))) == (Lp.Rest{}, (Lp.Paused{}, (S.iter(s), (S.left(s), (S.deadline(s), (S.cond(s), S.last(s))))))) : Lp.Act & (Lp.Phase & (Nat & (Maybe<&2, Nat> & (Maybe<&2, Nat> & (Lp.Cond & Lp.Last)))))}

law loop_paused_waits:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for k: Nat
  for o: Lp.Out
  for ev: Lp.Evid
  for bl: Bool
  for now: Nat
  for fu: Bool
  for t: String
  {Lp.step(Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}, Lp.Settled{k, o, bl, now, fu}) == (Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}, Lp.Rest{}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}, Lp.Judged{k, ev, bl, now, fu}) == (Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}, Lp.Rest{}) : Lp.St & Lp.Act} &
  {Lp.step(Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}, Lp.Prompt{t}) == (Lp.St{Lp.Turn{}, 1n+i, l, d, c, t, 0n, x}, Lp.Adopt{1n+i}) : Lp.St & Lp.Act}

law loop_report_names_the_end:
  for +s: Lp.St
  for +e: Lp.Ev
  for w: Lp.End
  for h: {S.does(s, e) == Lp.Report{w} : Lp.Act}
  {S.phase(S.next(s, e)) == Lp.Ended{w} : Lp.Phase}

law loop_end_keeps_iteration:
  for +s: Lp.St
  for +e: Lp.Ev
  for w: Lp.End
  for h: {S.does(s, e) == Lp.Report{w} : Lp.Act}
  {S.iter(S.next(s, e)) == S.iter(s) : Nat}

law loop_restart_changes_nothing:
  for +s: Lp.St
  {S.next(s, Lp.Restart{}) == s : Lp.St}

law loop_restart_resumes_submit:
  for +s: Lp.St
  for +e: Lp.Ev
  for k: Nat
  for t: String
  for h: {S.does(s, e) == Lp.Submit{k, t} : Lp.Act}
  {S.does(S.next(s, e), Lp.Restart{}) == Lp.Resume{k, t} : Lp.Act}

law loop_restart_resumes_adopted:
  for +s: Lp.St
  for t: String
  for on: {S.is_on(S.phase(s)) == True{} : Bool}
  {S.does(S.next(s, Lp.Prompt{t}), Lp.Restart{}) == Lp.Resume{1n+S.iter(s), t} : Lp.Act}

law loop_restart_rejudges:
  for +s: Lp.St
  for +e: Lp.Ev
  for k: Nat
  for h: {S.does(s, e) == Lp.Judge{k} : Lp.Act}
  {S.does(S.next(s, e), Lp.Restart{}) == Lp.Judge{k} : Lp.Act}

law loop_restart_idle_rests:
  for +s: Lp.St
  for h: {Bool.or(S.is_turn(S.phase(s)), S.is_judging(S.phase(s))) == False{} : Bool}
  {S.does(s, Lp.Restart{}) == Lp.Rest{} : Lp.Act}

law loop_take_up_resumes:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  {(S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Restart{}), S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Restart{})) == (Lp.Resume{i, b}, Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}) : Lp.Act & Lp.St}

law loop_take_up_judges:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  {Lp.step(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Restart{}), Lp.Settled{i, Lp.Ran{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, 0n, x}, Lp.Judge{i}) : Lp.St & Lp.Act} &
  {Lp.step(S.next(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Restart{}), Lp.Settled{i, Lp.Errored{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, 1n+f, x}, Lp.Judge{i}) : Lp.St & Lp.Act}

law loop_take_up_continues:
  for i: Nat
  for b: String
  for f: Nat
  for x: Lp.Last
  for now: Nat
  for hf: {Nat.is_lt(f, 2n) == True{} : Bool}
  {Lp.step(S.next(Lp.St{Lp.Turn{}, i, None{}, None{}, Lp.NoCond{}, b, f, x}, Lp.Restart{}), Lp.Settled{i, Lp.Ran{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, None{}, Lp.NoCond{}, b, 0n, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act} &
  {Lp.step(S.next(Lp.St{Lp.Turn{}, i, None{}, None{}, Lp.NoCond{}, b, f, x}, Lp.Restart{}), Lp.Settled{i, Lp.Errored{}, False{}, now, True{}}) == (Lp.St{Lp.Turn{}, 1n+i, None{}, None{}, Lp.NoCond{}, b, 1n+f, x}, Lp.Submit{1n+i, b}) : Lp.St & Lp.Act}

law loop_redelivery_is_noop:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {S.once(e) == True{} : Bool}
  {Lp.step(S.next(s, e), e) == (S.next(s, e), Lp.Rest{}) : Lp.St & Lp.Act}

law loop_stale_turn_ignored:
  for +s: Lp.St
  for k: Nat
  for o: Lp.Out
  for bl: Bool
  for now: Nat
  for fu: Bool
  for h: {Bool.and(S.is_turn(S.phase(s)), Nat.is_eq(k, S.iter(s))) == False{} : Bool}
  {Lp.step(s, Lp.Settled{k, o, bl, now, fu}) == (s, Lp.Rest{}) : Lp.St & Lp.Act}

law loop_stale_check_ignored:
  for +s: Lp.St
  for k: Nat
  for ev: Lp.Evid
  for bl: Bool
  for now: Nat
  for fu: Bool
  for h: {Bool.and(S.is_judging(S.phase(s)), Nat.is_eq(k, S.iter(s))) == False{} : Bool}
  {Lp.step(s, Lp.Judged{k, ev, bl, now, fu}) == (s, Lp.Rest{}) : Lp.St & Lp.Act}

law loop_blocked_waits:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {S.blocked(e) == True{} : Bool}
  {(S.next(s, e), S.waits(S.does(s, e))) == (s, True{}) : Lp.St & Bool}

law loop_blocked_defers:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for o: Lp.Out
  for ev: Lp.Evid
  for now: Nat
  for fu: Bool
  {S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, o, True{}, now, fu}) == Lp.Defer{} : Lp.Act} &
  {S.does(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, True{}, now, fu}) == Lp.Defer{} : Lp.Act}

law loop_records_evidence:
  for i: Nat
  for l: Maybe<&2, Nat>
  for d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for b: String
  for f: Nat
  for x: Lp.Last
  for +ev: Lp.Evid
  for now: Nat
  for fu: Bool
  for hc: {S.has_cond(c) == True{} : Bool}
  for hd: {S.decides(ev) == True{} : Bool}
  {S.last(S.next(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, False{}, now, fu})) == Lp.Check{i, ev} : Lp.Last}

law loop_evidence_only_from_checks:
  for +s: Lp.St
  for +e: Lp.Ev
  for h: {Bool.or(S.is_enter(e), S.is_judged(e)) == False{} : Bool}
  {S.last(S.next(s, e)) == S.last(s) : Lp.Last}
