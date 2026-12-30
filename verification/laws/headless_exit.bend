import Base
import ../bend/headless_exit.bend as Hx
import ../bend/ffi_headless_exit.bend as FHx
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/durable/headless.bend as Sp
import ../spec/durable/headless_wire.bend as SpW

def code_of(v: Hx.Verdict) -> Nat:
  match v:
    case Hx.Verdict{n, c}:
      n

def cause_of(v: Hx.Verdict) -> Hx.Cause:
  match v:
    case Hx.Verdict{n, c}:
      c

def holds_not(m: Maybe<&2, Hx.Cause>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      False{}

def only_excused(m: Maybe<&2, Hx.Cause>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      Sp.excused(x)

def no_failure(f: Hx.Facts) -> Bool:
  match f:
    case Hx.Facts{cf, w, run, p, c, ba}:
      Bool.and(Bool.not(cf), Bool.and(holds_not(Sp.wait_cause(w)), Bool.and(holds_not(Sp.run_cause(run)), Bool.and(holds_not(Sp.primary_cause(p)), Bool.not(c)))))

def budget_limited(f: Hx.Facts) -> Bool:
  match f:
    case Hx.Facts{cf, w, run, p, c, ba}:
      Bool.and(ba, Bool.and(Bool.not(cf), Bool.and(only_excused(Sp.wait_cause(w)), Bool.and(only_excused(Sp.run_cause(run)), Bool.and(only_excused(Sp.primary_cause(p)), Bool.not(c))))))

def succeeded(c: Hx.Cause) -> Bool:
  match c:
    case Hx.CAnswered{}:
      True{}
    case Hx.CCommandFailed{}:
      False{}
    case Hx.CGaveUp{}:
      False{}
    case Hx.CRunFailed{r}:
      False{}
    case Hx.CProviderError{}:
      False{}
    case Hx.CAborted{}:
      False{}
    case Hx.CUnfinished{}:
      False{}
    case Hx.CSlashFailed{}:
      False{}
    case Hx.CCompactionFailed{}:
      False{}
    case Hx.CBudgetLimited{}:
      True{}
    case Hx.CBudgetUnanswered{}:
      False{}

law headless_exit_zero_iff_no_failure:
  for +f: Hx.Facts
  {Nat.is_eq(code_of(Hx.decide(f)), 0n) == Bool.or(no_failure(f), budget_limited(f)) : Bool}

law headless_exit_code_at_most_one:
  for +f: Hx.Facts
  {Nat.is_le(code_of(Hx.decide(f)), 1n) == True{} : Bool}

law headless_exit_code_zero_iff_success:
  for +c: Hx.Cause
  {Nat.is_eq(Hx.code(c), 0n) == succeeded(c) : Bool} & {Nat.is_le(Hx.code(c), 1n) == True{} : Bool}

law headless_exit_command_failed_fails:
  for w: Hx.Wait
  for r: Hx.Run
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{True{}, w, r, p, c, ba})) == 1n : Nat}

law headless_exit_gave_up_fails:
  for cf: Bool
  for r: Hx.Run
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, Hx.GaveUp{}, r, p, c, ba})) == 1n : Nat}

law headless_exit_model_error_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.ModelError{}}, p, c, ba})) == 1n : Nat}

law headless_exit_run_limit_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.RunLimit{}}, p, c, ba})) == 1n : Nat}

law headless_exit_no_model_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.NoModel{}}, p, c, ba})) == 1n : Nat}

law headless_exit_forced_tool_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.ForcedTool{}}, p, c, ba})) == 1n : Nat}

law headless_exit_faulted_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Faulted{}}, p, c, ba})) == 1n : Nat}

law headless_exit_run_aborted_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Aborted{}}, p, c, ba})) == 1n : Nat}

law headless_exit_other_reason_fails:
  for cf: Bool
  for w: Hx.Wait
  for p: Hx.Primary
  for c: Bool
  for ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Other{}}, p, c, ba})) == 1n : Nat}

law headless_exit_provider_error_fails:
  for cf: Bool
  for w: Hx.Wait
  for r: Hx.Run
  for c: Bool
  for +ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PProviderError{}, c, ba})) == 1n : Nat}

law headless_exit_aborted_fails:
  for cf: Bool
  for w: Hx.Wait
  for r: Hx.Run
  for c: Bool
  for +ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PAborted{}, c, ba})) == 1n : Nat}

law headless_exit_unfinished_fails:
  for cf: Bool
  for w: Hx.Wait
  for r: Hx.Run
  for c: Bool
  for +ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PUnfinished{}, c, ba})) == 1n : Nat}

law headless_exit_slash_failed_fails:
  for cf: Bool
  for w: Hx.Wait
  for r: Hx.Run
  for c: Bool
  for +ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PSlashFailed{}, c, ba})) == 1n : Nat}

law headless_exit_compaction_failed_fails:
  for cf: Bool
  for w: Hx.Wait
  for r: Hx.Run
  for p: Hx.Primary
  for +ba: Bool
  {code_of(Hx.decide(Hx.Facts{cf, w, r, p, True{}, ba})) == 1n : Nat}

law headless_exit_cause_is_first_failure:
  for +f: Hx.Facts
  {cause_of(Hx.decide(f)) == Sp.exit_cause(f) : Hx.Cause}

law headless_exit_unfailed_run_neutral:
  for +cf: Bool
  for +w: Hx.Wait
  for +p: Hx.Primary
  for +c: Bool
  for +ba: Bool
  {[Hx.decide(Hx.Facts{cf, w, Hx.Answered{}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Reset{}}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Stale{}}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.Withdrawn{}}, p, c, ba})] == [Hx.decide(Hx.Facts{cf, w, Hx.NoRun{}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.NoRun{}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.NoRun{}, p, c, ba}), Hx.decide(Hx.Facts{cf, w, Hx.NoRun{}, p, c, ba})] : List<&2, Hx.Verdict>}

law headless_exit_budget_limited_zero:
  for +f: Hx.Facts
  for limited: {budget_limited(f) == True{} : Bool}
  {Hx.decide(f) == Hx.Verdict{0n, Hx.CBudgetLimited{}} : Hx.Verdict}

law headless_exit_budget_unanswered_fails:
  for +cf: Bool
  for +w: Hx.Wait
  for +r: Hx.Run
  for +p: Hx.Primary
  for +c: Bool
  {[code_of(Hx.decide(Hx.Facts{cf, Hx.BudgetDeadline{}, r, p, c, False{}})), code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.BudgetRefused{}}, p, c, False{}})), code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PBudgetRefused{}, c, False{}}))] == [1n, 1n, 1n] : List<&2, Nat>}

law headless_exit_budget_keeps_other_failures:
  for +cf: Bool
  for +w: Hx.Wait
  for +r: Hx.Run
  for +p: Hx.Primary
  for +c: Bool
  {[code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.ModelError{}}, p, c, True{}})), code_of(Hx.decide(Hx.Facts{cf, Hx.GaveUp{}, r, p, c, True{}})), code_of(Hx.decide(Hx.Facts{True{}, w, r, p, c, True{}})), code_of(Hx.decide(Hx.Facts{cf, w, r, p, True{}, True{}}))] == [1n, 1n, 1n, 1n] : List<&2, Nat>}

law headless_exit_budget_example:
  {[Hx.decide(Hx.Facts{False{}, Hx.BudgetDeadline{}, Hx.Answered{}, Hx.PAnswer{}, False{}, True{}}), Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.Unanswered{Hx.BudgetRefused{}}, Hx.PBudgetRefused{}, False{}, True{}}), Hx.decide(Hx.Facts{False{}, Hx.BudgetDeadline{}, Hx.Answered{}, Hx.PAnswer{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.Unanswered{Hx.BudgetRefused{}}, Hx.PBudgetRefused{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.BudgetDeadline{}, Hx.Unanswered{Hx.ModelError{}}, Hx.PProviderError{}, False{}, True{}})] == [Hx.Verdict{0n, Hx.CBudgetLimited{}}, Hx.Verdict{0n, Hx.CBudgetLimited{}}, Hx.Verdict{1n, Hx.CBudgetUnanswered{}}, Hx.Verdict{1n, Hx.CBudgetUnanswered{}}, Hx.Verdict{1n, Hx.CRunFailed{Hx.ModelError{}}}] : List<&2, Hx.Verdict>}

law headless_exit_example:
  {[Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.Answered{}, Hx.PAnswer{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.NoRun{}, Hx.PSlashOk{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.Unanswered{Hx.ModelError{}}, Hx.PProviderError{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.Quiet{}, Hx.Unanswered{Hx.Stale{}}, Hx.PUnfinished{}, False{}, False{}}), Hx.decide(Hx.Facts{False{}, Hx.GaveUp{}, Hx.Answered{}, Hx.PAnswer{}, False{}, False{}}), Hx.decide(Hx.Facts{True{}, Hx.Quiet{}, Hx.NoRun{}, Hx.PNothing{}, False{}, False{}})] == [Hx.Verdict{0n, Hx.CAnswered{}}, Hx.Verdict{0n, Hx.CAnswered{}}, Hx.Verdict{1n, Hx.CRunFailed{Hx.ModelError{}}}, Hx.Verdict{1n, Hx.CUnfinished{}}, Hx.Verdict{1n, Hx.CGaveUp{}}, Hx.Verdict{1n, Hx.CCommandFailed{}}] : List<&2, Hx.Verdict>}

law headless_exit_entry_answers:
  for +f: Hx.Facts
  {FHx.ffi(SpW.w_exit_req(f, "")) == SpW.w_verdict(Hx.decide(f), "") : String}

law headless_exit_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FHx.ffi(s)) == False{} : Bool}
  exs f: Hx.Facts
  {s == SpW.w_exit_req(f, "") : String}

law headless_exit_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FHx.ffi(s)) == True{} : Bool}
  {FHx.ffi(s) == Wr.err("headless_exit: malformed request") : String}

law headless_exit_entry_left_over:
  for +f: Hx.Facts
  for +ch: Char
  for +t: String
  {FHx.ffi(SpW.w_exit_req(f, SCon{ch, t})) == Wr.err("headless_exit: malformed request") : String}

law headless_exit_entry_example:
  {[FHx.ffi("F0,1,1,FF"), FHx.ffi("F0,2,0,1,FF"), FHx.ffi("F0,2,7,4,FF"), FHx.ffi("F0,0,0,TF"), FHx.ffi("F2,1,1,FT"), FHx.ffi("F2,2,10,7,FF"), FHx.ffi("F0,2,11,1,FF"), FHx.ffi("F3,1,1,FF"), FHx.ffi("F0,1,1,F"), FHx.ffi("F0,1,1,FFx")] == ["0,0,", "1,3,0,", "1,5,", "1,8,", "0,9,", "1,10,", Wr.err("headless_exit: malformed request"), Wr.err("headless_exit: malformed request"), Wr.err("headless_exit: malformed request"), Wr.err("headless_exit: malformed request")] : List<&2, String>}
