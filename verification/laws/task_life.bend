import Base
import ../bend/task_life.bend as Tl
import ../bend/ffi_task_life.bend as FTl
import ../bend/submission.bend as Sb
import ../bend/wire.bend as Wr
import ../spec/durable/task_life.bend as Sp
import ../spec/durable/task_life_wire.bend as SpW
import ./base.bend as LawsBase

law task_life_live_steps:
  for +s: Tl.St
  for +c: Nat
  for +o: Tl.Outcome
  for h: Bool
  for live: {Sp.st_cp(s) == Some{c} : Maybe<&2, Nat>}
  {Tl.step(s, Tl.Reserve{}) == Done{Tl.Running{c}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(s, Tl.Settle{o, True{}}) == Done{Tl.Completing{o}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(s, Tl.Settle{o, False{}}) == Done{Tl.Terminal{o}} : Result<&2, &2, Tl.Why, Tl.St>} & {Tl.step(s, Tl.Finalize{h}) == Fail{Tl.NotHeld{}} : Result<&2, &2, Tl.Why, Tl.St>}))

law task_life_only_running_commits:
  for +s: Tl.St
  for n: Tl.Next
  for h: Bool
  for live: {Sp.st_out(s) == None{} : Maybe<&2, Tl.Outcome>}
  for idle: {Sp.is_running(s) == False{} : Bool}
  {Tl.step(s, Tl.Commit{n, h}) == Fail{Tl.NotRunning{}} : Result<&2, &2, Tl.Why, Tl.St>} & {Tl.step(s, Tl.Requeue{}) == Fail{Tl.NotRunning{}} : Result<&2, &2, Tl.Why, Tl.St>}

law task_life_running_commits:
  for +c: Nat
  for +d: Nat
  for p: Tl.Policy
  for +o: Tl.Outcome
  for +h: Bool
  {Tl.step(Tl.Running{c}, Tl.Commit{Tl.NRun{d}, h}) == Done{Tl.Running{d}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Running{c}, Tl.Commit{Tl.NWait{d, p}, h}) == Done{Tl.Waiting{d, p}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Running{c}, Tl.Commit{Tl.NEnd{o}, True{}}) == Done{Tl.Completing{o}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Running{c}, Tl.Commit{Tl.NEnd{o}, False{}}) == Done{Tl.Terminal{o}} : Result<&2, &2, Tl.Why, Tl.St>} & {Tl.step(Tl.Running{c}, Tl.Requeue{}) == Done{Tl.Pending{c}} : Result<&2, &2, Tl.Why, Tl.St>})))

law task_life_held_steps:
  for +o: Tl.Outcome
  for n: Tl.Next
  for q: Tl.Outcome
  for +h: Bool
  {Tl.step(Tl.Completing{o}, Tl.Reserve{}) == Fail{Tl.Held{}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Completing{o}, Tl.Commit{n, h}) == Fail{Tl.Held{}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Completing{o}, Tl.Requeue{}) == Fail{Tl.Held{}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Completing{o}, Tl.Settle{q, h}) == Fail{Tl.Held{}} : Result<&2, &2, Tl.Why, Tl.St>} & ({Tl.step(Tl.Completing{o}, Tl.Finalize{True{}}) == Done{Tl.Completing{o}} : Result<&2, &2, Tl.Why, Tl.St>} & {Tl.step(Tl.Completing{o}, Tl.Finalize{False{}}) == Done{Tl.Terminal{o}} : Result<&2, &2, Tl.Why, Tl.St>}))))

law task_life_terminal_absorbs:
  for +o: Tl.Outcome
  for e: Tl.Ev
  {Tl.step(Tl.Terminal{o}, e) == Fail{Tl.Ended{}} : Result<&2, &2, Tl.Why, Tl.St>} & {Tl.resume(Tl.Terminal{o}) == (Tl.Terminal{o}, False{}) : Tl.St & Bool}

law task_life_outcome_once:
  for +o: Tl.Outcome
  for e: Tl.Ev
  {Sp.outcome_after(Tl.step(Tl.Completing{o}, e), o) == Some{o} : Maybe<&2, Tl.Outcome>}

law task_life_forward_only:
  for +s: Tl.St
  for e: Tl.Ev
  {Sp.forward_ok(s, Tl.step(s, e)) == True{} : Bool} & {Sp.forward_ok(s, Done{Sp.resumed(Tl.resume(s))}) == True{} : Bool}

law task_life_resume_keeps_checkpoint:
  for +s: Tl.St
  {Sp.st_cp(Sp.resumed(Tl.resume(s))) == Sp.st_cp(s) : Maybe<&2, Nat>} & {Sp.st_out(Sp.resumed(Tl.resume(s))) == Sp.st_out(s) : Maybe<&2, Tl.Outcome>} & {Sp.is_running(Sp.resumed(Tl.resume(s))) == False{} : Bool}

law task_life_resume_moves_only_running:
  for +s: Tl.St
  for +c: Nat
  for idle: {Sp.is_running(s) == False{} : Bool}
  {Sp.resumed(Tl.resume(s)) == s : Tl.St} & {Sp.resumed(Tl.resume(Tl.Running{c})) == Tl.Pending{c} : Tl.St}

law task_life_resume_rechecks_fail_fast:
  for +c: Nat
  {Sp.recheck(Tl.resume(Tl.Waiting{c, Tl.FailFast{}})) == True{} : Bool}

law task_life_resume_rechecks_only_fail_fast:
  for +s: Tl.St
  for yes: {Sp.recheck(Tl.resume(s)) == True{} : Bool}
  exs c: Nat
  {s == Tl.Waiting{c, Tl.FailFast{}} : Tl.St}

law task_life_join_may_run:
  for +p: Tl.Policy
  for +live: List<&2, Bool>
  for +failed: List<&2, Bool>
  {Sp.may_run(Tl.join(p, live, failed)) == Nat.is_eq(Sp.count(live), 0n) : Bool} & {List.length(&2, Bool, Sp.marks(Tl.join(p, live, failed))) == List.length(&2, Bool, live) : Nat}

law task_life_join_marks_live_unfailed:
  for +p: Tl.Policy
  for +live: List<&2, Bool>
  for +failed: List<&2, Bool>
  for +i: Nat
  for hit: {Sp.at(Sp.marks(Tl.join(p, live, failed)), i) == True{} : Bool}
  {Sp.at(live, i) == True{} : Bool} & {Sp.at(failed, i) == False{} : Bool}

law task_life_join_all_settled_quiet:
  for live: List<&2, Bool>
  for failed: List<&2, Bool>
  {Sp.count(Sp.marks(Tl.join(Tl.AllSettled{}, live, failed))) == 0n : Nat}

law task_life_join_fail_fast_quiet:
  for live: List<&2, Bool>
  for +failed: List<&2, Bool>
  for none: {Sp.count(failed) == 0n : Nat}
  {Sp.count(Sp.marks(Tl.join(Tl.FailFast{}, live, failed))) == 0n : Nat}

law task_life_join_fail_fast_aborts:
  for +live: List<&2, Bool>
  for +failed: List<&2, Bool>
  for +i: Nat
  for j: Nat
  for one: {Sp.at(failed, j) == True{} : Bool}
  for up: {Sp.at(live, i) == True{} : Bool}
  for ok: {Sp.at(failed, i) == False{} : Bool}
  {Sp.at(Sp.marks(Tl.join(Tl.FailFast{}, live, failed)), i) == True{} : Bool}

law task_life_mark_merge:
  for +a: Tl.Mark
  for +b: Tl.Mark
  {Tl.merge(a, b) == Sp.merge_spec(a, b) : Tl.Mark}

law task_life_cascade_keeps_others:
  for +s: Tl.St
  for +m: Tl.Mark
  for +rs: List<&2, Tl.Row>
  for +i: Nat
  for idle: {Sp.hit_at(rs, i) == False{} : Bool}
  {List.get(&2, Tl.Mark, Tl.cascade(s, m, rs), i) == Sp.row_mark(List.get(&2, Tl.Row, rs, i)) : Maybe<&2, Tl.Mark>}

law task_life_cascade_needs_intent:
  for +s: Tl.St
  for +m: Tl.Mark
  for +rs: List<&2, Tl.Row>
  for calm: {Bool.or(Sp.is_terminal(s), Bool.and(Nat.is_eq(Sp.mark_rank(m), 0n), Bool.not(Sp.bad_end(s)))) == True{} : Bool}
  {Tl.cascade(s, m, rs) == Sp.own_marks(rs) : List<&2, Tl.Mark>}

law task_life_cascade_request:
  for +s: Tl.St
  for +m: Tl.Mark
  for +rs: List<&2, Tl.Row>
  for +i: Nat
  for k: Tl.Mark
  for row: {List.get(&2, Tl.Row, rs, i) == Some{Tl.Row{True{}, False{}, k}} : Maybe<&2, Tl.Row>}
  for live: {Sp.is_terminal(s) == False{} : Bool}
  for why: {Bool.or(Nat.is_eq(Sp.mark_rank(m), 2n), Sp.bad_end(s)) == True{} : Bool}
  {List.get(&2, Tl.Mark, Tl.cascade(s, m, rs), i) == Some{Tl.Request{}} : Maybe<&2, Tl.Mark>}

law task_life_cascade_restart:
  for +s: Tl.St
  for +rs: List<&2, Tl.Row>
  for +i: Nat
  for +k: Tl.Mark
  for row: {List.get(&2, Tl.Row, rs, i) == Some{Tl.Row{True{}, False{}, k}} : Maybe<&2, Tl.Row>}
  for live: {Sp.is_terminal(s) == False{} : Bool}
  for calm: {Sp.bad_end(s) == False{} : Bool}
  {List.get(&2, Tl.Mark, Tl.cascade(s, Tl.Restart{}, rs), i) == Some{Sp.merge_spec(k, Tl.Restart{})} : Maybe<&2, Tl.Mark>}

law task_life_submission_forward:
  for +s: Sb.Sub
  for c: Sb.Change
  {Sp.sub_forward(s, Sb.step(s, c)) == True{} : Bool}

law task_life_example:
  {Tl.step(Tl.Pending{7n}, Tl.Reserve{}) == Done{Tl.Running{7n}} : Result<&2, &2, Tl.Why, Tl.St>} &
  {Tl.step(Tl.Running{7n}, Tl.Commit{Tl.NEnd{Tl.Outcome{Tl.RCompleted{}, 1n}}, True{}}) == Done{Tl.Completing{Tl.Outcome{Tl.RCompleted{}, 1n}}} : Result<&2, &2, Tl.Why, Tl.St>} &
  {Tl.step(Tl.Completing{Tl.Outcome{Tl.RCompleted{}, 1n}}, Tl.Finalize{False{}}) == Done{Tl.Terminal{Tl.Outcome{Tl.RCompleted{}, 1n}}} : Result<&2, &2, Tl.Why, Tl.St>} &
  {Tl.step(Tl.Running{7n}, Tl.Requeue{}) == Done{Tl.Pending{7n}} : Result<&2, &2, Tl.Why, Tl.St>} &
  {Tl.step(Tl.Waiting{7n, Tl.FailFast{}}, Tl.Commit{Tl.NRun{8n}, False{}}) == Fail{Tl.NotRunning{}} : Result<&2, &2, Tl.Why, Tl.St>} &
  {Tl.resume(Tl.Running{7n}) == (Tl.Pending{7n}, False{}) : Tl.St & Bool} &
  {Tl.join(Tl.FailFast{}, [True{}, False{}, True{}], [False{}, True{}, True{}]) == (False{}, [True{}, False{}, False{}]) : Bool & List<&2, Bool>} &
  {Tl.merge(Tl.Restart{}, Tl.Request{}) == Tl.Request{} : Tl.Mark}

law task_life_entry_answers:
  for +q: FTl.Req
  for fit: {SpW.fit_req(q) == True{} : Bool}
  {FTl.ffi(SpW.w_req(q, "")) == SpW.w_reply(q) : String}

law task_life_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTl.ffi(s)) == False{} : Bool}
  exs q: FTl.Req
  {s == SpW.w_req(q, "") : String} & {SpW.fit_req(q) == True{} : Bool}

law task_life_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FTl.ffi(s)) == True{} : Bool}
  {FTl.ffi(s) == Wr.err("task_life: malformed request") : String}

law task_life_entry_example:
  {[FTl.ffi("0,0,7,0,"), FTl.ffi("0,1,7,1,2,0,9,T"), FTl.ffi("0,1,7,1,2,0,9,F"), FTl.ffi("0,4,0,0,0,"), FTl.ffi("1,1,5,"), FTl.ffi("1,2,5,0,"), FTl.ffi("2,0,3,TFF3,FTF"), FTl.ffi("3,1,2,"), FTl.ffi("4,3,1,0,0,3,TF0,FF1,TT0,"), FTl.ffi("0,0,7,0,x"), FTl.ffi("9,")] == ["1,1,7,", "1,3,0,9,", "1,4,0,9,", "0,0,", "0,5,F", "2,5,0,T", "F3,TFF", "2,", "3,2,1,0,", Wr.err("task_life: malformed request"), Wr.err("task_life: malformed request")] : List<&2, String>}
