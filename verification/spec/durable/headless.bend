import Base
import ../../bend/headless_settle.bend as Hs
import ../../bend/headless_exit.bend as Hx

def quiet(f: Hs.Facts) -> Bool:
  match f:
    case Hs.Facts{b, j, k, c, w, x, u, l}:
      Bool.and(Bool.not(b), Bool.and(Nat.is_eq(j, 0n), Bool.and(Nat.is_eq(k, 0n), Bool.and(Nat.is_eq(c, 0n), Bool.and(Nat.is_eq(w, 0n), Bool.and(Nat.is_eq(x, 0n), Bool.not(u)))))))

def when(b: Bool, c: Hx.Cause) -> Maybe<&2, Hx.Cause>:
  match b:
    case True{}:
      Some{c}
    case False{}:
      None{}

def run_fails(r: Hx.Reason) -> Bool:
  match r:
    case Hx.ModelError{}:
      True{}
    case Hx.RunLimit{}:
      True{}
    case Hx.NoModel{}:
      True{}
    case Hx.ForcedTool{}:
      True{}
    case Hx.Faulted{}:
      True{}
    case Hx.Aborted{}:
      True{}
    case Hx.Reset{}:
      False{}
    case Hx.Stale{}:
      False{}
    case Hx.Withdrawn{}:
      False{}
    case Hx.Other{}:
      True{}
    case Hx.BudgetRefused{}:
      False{}

def reason_cause(+r: Hx.Reason) -> Maybe<&2, Hx.Cause>:
  match r:
    case Hx.BudgetRefused{}:
      Some{Hx.CBudgetUnanswered{}}
    case Hx.ModelError{}:
      when(run_fails(Hx.ModelError{}), Hx.CRunFailed{Hx.ModelError{}})
    case Hx.RunLimit{}:
      when(run_fails(Hx.RunLimit{}), Hx.CRunFailed{Hx.RunLimit{}})
    case Hx.NoModel{}:
      when(run_fails(Hx.NoModel{}), Hx.CRunFailed{Hx.NoModel{}})
    case Hx.ForcedTool{}:
      when(run_fails(Hx.ForcedTool{}), Hx.CRunFailed{Hx.ForcedTool{}})
    case Hx.Faulted{}:
      when(run_fails(Hx.Faulted{}), Hx.CRunFailed{Hx.Faulted{}})
    case Hx.Aborted{}:
      when(run_fails(Hx.Aborted{}), Hx.CRunFailed{Hx.Aborted{}})
    case Hx.Reset{}:
      when(run_fails(Hx.Reset{}), Hx.CRunFailed{Hx.Reset{}})
    case Hx.Stale{}:
      when(run_fails(Hx.Stale{}), Hx.CRunFailed{Hx.Stale{}})
    case Hx.Withdrawn{}:
      when(run_fails(Hx.Withdrawn{}), Hx.CRunFailed{Hx.Withdrawn{}})
    case Hx.Other{}:
      when(run_fails(Hx.Other{}), Hx.CRunFailed{Hx.Other{}})

def run_cause(run: Hx.Run) -> Maybe<&2, Hx.Cause>:
  match run:
    case Hx.NoRun{}:
      None{}
    case Hx.Answered{}:
      None{}
    case Hx.Unanswered{r}:
      reason_cause(r)

def primary_cause(p: Hx.Primary) -> Maybe<&2, Hx.Cause>:
  match p:
    case Hx.PNothing{}:
      None{}
    case Hx.PAnswer{}:
      None{}
    case Hx.PUnfinished{}:
      Some{Hx.CUnfinished{}}
    case Hx.PProviderError{}:
      Some{Hx.CProviderError{}}
    case Hx.PAborted{}:
      Some{Hx.CAborted{}}
    case Hx.PSlashOk{}:
      None{}
    case Hx.PSlashFailed{}:
      Some{Hx.CSlashFailed{}}
    case Hx.PBudgetRefused{}:
      Some{Hx.CBudgetUnanswered{}}

def wait_cause(w: Hx.Wait) -> Maybe<&2, Hx.Cause>:
  match w:
    case Hx.Quiet{}:
      None{}
    case Hx.GaveUp{}:
      Some{Hx.CGaveUp{}}
    case Hx.BudgetDeadline{}:
      Some{Hx.CBudgetUnanswered{}}

def excused(c: Hx.Cause) -> Bool:
  match c:
    case Hx.CAnswered{}:
      False{}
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
      False{}
    case Hx.CBudgetUnanswered{}:
      True{}

def first(cs: List<&2, Maybe<&2, Hx.Cause>>, end: Hx.Cause) -> Hx.Cause:
  match cs:
    case Nil{}:
      end
    case Con{m, rest}:
      match m:
        case None{}:
          first(rest, end)
        case Some{c}:
          c

def counts(m: Maybe<&2, Hx.Cause>, ba: Bool) -> Maybe<&2, Hx.Cause>:
  match m:
    case None{}:
      None{}
    case Some{+x}:
      match ba:
        case False{}:
          Some{x}
        case True{}:
          when(Bool.not(excused(x)), x)

def unfailed(ba: Bool) -> Hx.Cause:
  match ba:
    case True{}:
      Hx.CBudgetLimited{}
    case False{}:
      Hx.CAnswered{}

def failures(f: Hx.Facts) -> List<&2, Maybe<&2, Hx.Cause>>:
  match f:
    case Hx.Facts{cf, w, run, p, c, +ba}:
      [when(cf, Hx.CCommandFailed{}), counts(wait_cause(w), ba), counts(run_cause(run), ba), counts(primary_cause(p), ba), when(c, Hx.CCompactionFailed{})]

def delivered(f: Hx.Facts) -> Bool:
  match f:
    case Hx.Facts{cf, w, run, p, c, ba}:
      ba

def exit_cause(+f: Hx.Facts) -> Hx.Cause:
  first(failures(f), unfailed(delivered(f)))
