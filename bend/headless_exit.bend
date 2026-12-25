import Base

type Wait is Data:
  Quiet{}
  GaveUp{}
  BudgetDeadline{}

type Reason is Data:
  ModelError{}
  RunLimit{}
  NoModel{}
  ForcedTool{}
  Faulted{}
  Aborted{}
  Reset{}
  Stale{}
  Withdrawn{}
  Other{}
  BudgetRefused{}

type Run is Data:
  NoRun{}
  Answered{}
  Unanswered{reason: Reason}

type Primary is Data:
  PNothing{}
  PAnswer{}
  PUnfinished{}
  PProviderError{}
  PAborted{}
  PSlashOk{}
  PSlashFailed{}
  PBudgetRefused{}

type Facts is Data:
  Facts{command_failed: Bool, wait: Wait, run: Run, primary: Primary, compaction_failed: Bool, budget_answered: Bool}

type Cause is Data:
  CAnswered{}
  CCommandFailed{}
  CGaveUp{}
  CRunFailed{reason: Reason}
  CProviderError{}
  CAborted{}
  CUnfinished{}
  CSlashFailed{}
  CCompactionFailed{}
  CBudgetLimited{}
  CBudgetUnanswered{}

type Verdict is Data:
  Verdict{code: Nat, cause: Cause}

def code(c: Cause) -> Nat:
  match c:
    case CAnswered{}:
      0n
    case CCommandFailed{}:
      1n
    case CGaveUp{}:
      1n
    case CRunFailed{r}:
      1n
    case CProviderError{}:
      1n
    case CAborted{}:
      1n
    case CUnfinished{}:
      1n
    case CSlashFailed{}:
      1n
    case CCompactionFailed{}:
      1n
    case CBudgetLimited{}:
      0n
    case CBudgetUnanswered{}:
      1n

def verdict(+c: Cause) -> Verdict:
  Verdict{code(c), c}

def excuse(budget_answered: Bool, next: Cause) -> Cause:
  match budget_answered:
    case True{}:
      next
    case False{}:
      CBudgetUnanswered{}

def by_flags(compaction_failed: Bool, budget_answered: Bool) -> Cause:
  match compaction_failed:
    case True{}:
      CCompactionFailed{}
    case False{}:
      match budget_answered:
        case True{}:
          CBudgetLimited{}
        case False{}:
          CAnswered{}

def by_primary(p: Primary, compaction_failed: Bool, +budget_answered: Bool) -> Cause:
  match p:
    case PNothing{}:
      by_flags(compaction_failed, budget_answered)
    case PAnswer{}:
      by_flags(compaction_failed, budget_answered)
    case PUnfinished{}:
      CUnfinished{}
    case PProviderError{}:
      CProviderError{}
    case PAborted{}:
      CAborted{}
    case PSlashOk{}:
      by_flags(compaction_failed, budget_answered)
    case PSlashFailed{}:
      CSlashFailed{}
    case PBudgetRefused{}:
      excuse(budget_answered, by_flags(compaction_failed, budget_answered))

def by_reason(r: Reason, p: Primary, compaction_failed: Bool, +budget_answered: Bool) -> Cause:
  match r:
    case ModelError{}:
      CRunFailed{ModelError{}}
    case RunLimit{}:
      CRunFailed{RunLimit{}}
    case NoModel{}:
      CRunFailed{NoModel{}}
    case ForcedTool{}:
      CRunFailed{ForcedTool{}}
    case Faulted{}:
      CRunFailed{Faulted{}}
    case Aborted{}:
      CRunFailed{Aborted{}}
    case Reset{}:
      by_primary(p, compaction_failed, budget_answered)
    case Stale{}:
      by_primary(p, compaction_failed, budget_answered)
    case Withdrawn{}:
      by_primary(p, compaction_failed, budget_answered)
    case Other{}:
      CRunFailed{Other{}}
    case BudgetRefused{}:
      excuse(budget_answered, by_primary(p, compaction_failed, budget_answered))

def by_run(run: Run, p: Primary, compaction_failed: Bool, budget_answered: Bool) -> Cause:
  match run:
    case NoRun{}:
      by_primary(p, compaction_failed, budget_answered)
    case Answered{}:
      by_primary(p, compaction_failed, budget_answered)
    case Unanswered{r}:
      by_reason(r, p, compaction_failed, budget_answered)

def by_wait(w: Wait, run: Run, p: Primary, compaction_failed: Bool, +budget_answered: Bool) -> Cause:
  match w:
    case Quiet{}:
      by_run(run, p, compaction_failed, budget_answered)
    case GaveUp{}:
      CGaveUp{}
    case BudgetDeadline{}:
      excuse(budget_answered, by_run(run, p, compaction_failed, budget_answered))

def cause(f: Facts) -> Cause:
  match f:
    case Facts{command_failed, w, run, p, compaction_failed, budget_answered}:
      match command_failed:
        case True{}:
          CCommandFailed{}
        case False{}:
          by_wait(w, run, p, compaction_failed, budget_answered)

def decide(f: Facts) -> Verdict:
  verdict(cause(f))
