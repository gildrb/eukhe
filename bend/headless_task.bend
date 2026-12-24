import Base
import ./headless_exit.bend as Hx

type Report is Data:
  RUnasked{}
  RDone{}
  RLeft{}
  RUnjudged{}

type Facts is Data:
  Facts{cause: Hx.Cause, acted: Bool, report: Report}

type Task is Data:
  Stands{}
  Incomplete{}
  Unjudged{}
  Ask{}

type Verdict is Data:
  Verdict{code: Nat, task: Task}

def answered(c: Hx.Cause) -> Bool:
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
      False{}
    case Hx.CBudgetUnanswered{}:
      False{}

def task.report(r: Report) -> Task:
  match r:
    case RUnasked{}:
      Ask{}
    case RDone{}:
      Stands{}
    case RLeft{}:
      Incomplete{}
    case RUnjudged{}:
      Unjudged{}

def task.acted(acted: Bool, r: Report) -> Task:
  match acted:
    case True{}:
      task.report(r)
    case False{}:
      Stands{}

def task.answer(answer: Bool, acted: Bool, r: Report) -> Task:
  match answer:
    case True{}:
      task.acted(acted, r)
    case False{}:
      Stands{}

def task(c: Hx.Cause, acted: Bool, r: Report) -> Task:
  task.answer(answered(c), acted, r)

def unjudged_code() -> Nat:
  3n

def verdict(c: Hx.Cause, t: Task) -> Verdict:
  match t:
    case Stands{}:
      Verdict{Hx.code(c), Stands{}}
    case Incomplete{}:
      Verdict{1n, Incomplete{}}
    case Unjudged{}:
      Verdict{unjudged_code(), Unjudged{}}
    case Ask{}:
      Verdict{unjudged_code(), Ask{}}

def decide(f: Facts) -> Verdict:
  match f:
    case Facts{+c, a, r}:
      verdict(c, task(c, a, r))
