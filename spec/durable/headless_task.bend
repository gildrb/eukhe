import Base
import ../../bend/headless_exit.bend as Hx
import ../../bend/headless_task.bend as Ht
import ../../bend/wire.bend as Wr
import ./headless_wire.bend as SpW

def exit_answered(c: Hx.Cause) -> Bool:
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

def report_left(r: Ht.Report) -> Bool:
  match r:
    case Ht.RUnasked{}:
      False{}
    case Ht.RDone{}:
      False{}
    case Ht.RLeft{}:
      True{}
    case Ht.RUnjudged{}:
      False{}

def report_unasked(r: Ht.Report) -> Bool:
  match r:
    case Ht.RUnasked{}:
      True{}
    case Ht.RDone{}:
      False{}
    case Ht.RLeft{}:
      False{}
    case Ht.RUnjudged{}:
      False{}

def report_unjudged(r: Ht.Report) -> Bool:
  match r:
    case Ht.RUnasked{}:
      False{}
    case Ht.RDone{}:
      False{}
    case Ht.RLeft{}:
      False{}
    case Ht.RUnjudged{}:
      True{}

def cause_of(f: Ht.Facts) -> Hx.Cause:
  match f:
    case Ht.Facts{c, a, r}:
      c

def unacted(f: Ht.Facts) -> Bool:
  match f:
    case Ht.Facts{c, a, r}:
      Bool.not(a)

def judged(f: Ht.Facts) -> Bool:
  match f:
    case Ht.Facts{c, a, r}:
      Bool.and(exit_answered(c), a)

def report_of(f: Ht.Facts) -> Ht.Report:
  match f:
    case Ht.Facts{c, a, r}:
      r

def unfinished(+f: Ht.Facts) -> Bool:
  Bool.and(judged(f), report_left(report_of(f)))

def unjudged(+f: Ht.Facts) -> Bool:
  Bool.and(judged(f), report_unjudged(report_of(f)))

def asks(+f: Ht.Facts) -> Bool:
  Bool.and(judged(f), report_unasked(report_of(f)))

def incomplete(v: Ht.Verdict) -> Bool:
  match v:
    case Ht.Verdict{n, t}:
      match t:
        case Ht.Stands{}:
          False{}
        case Ht.Incomplete{}:
          True{}
        case Ht.Unjudged{}:
          False{}
        case Ht.Ask{}:
          False{}

def unjudged_task(v: Ht.Verdict) -> Bool:
  match v:
    case Ht.Verdict{n, t}:
      match t:
        case Ht.Stands{}:
          False{}
        case Ht.Incomplete{}:
          False{}
        case Ht.Unjudged{}:
          True{}
        case Ht.Ask{}:
          False{}

def ask_task(v: Ht.Verdict) -> Bool:
  match v:
    case Ht.Verdict{n, t}:
      match t:
        case Ht.Stands{}:
          False{}
        case Ht.Incomplete{}:
          False{}
        case Ht.Unjudged{}:
          False{}
        case Ht.Ask{}:
          True{}

def unjudged_code() -> Nat:
  3n

def code_of(v: Ht.Verdict) -> Nat:
  match v:
    case Ht.Verdict{n, t}:
      n

def w_report(r: Ht.Report, rest: String) -> String:
  match r:
    case Ht.RUnasked{}:
      Wr.put_nat(0n, rest)
    case Ht.RDone{}:
      Wr.put_nat(1n, rest)
    case Ht.RLeft{}:
      Wr.put_nat(2n, rest)
    case Ht.RUnjudged{}:
      Wr.put_nat(3n, rest)

def w_task_req(f: Ht.Facts, rest: String) -> String:
  match f:
    case Ht.Facts{c, a, r}:
      SpW.w_cause(c, Wr.put_bool(a, w_report(r, rest)))

def w_task(t: Ht.Task, rest: String) -> String:
  match t:
    case Ht.Stands{}:
      Wr.put_nat(0n, rest)
    case Ht.Incomplete{}:
      Wr.put_nat(1n, rest)
    case Ht.Unjudged{}:
      Wr.put_nat(2n, rest)
    case Ht.Ask{}:
      Wr.put_nat(3n, rest)

def w_verdict(v: Ht.Verdict, rest: String) -> String:
  match v:
    case Ht.Verdict{n, t}:
      Wr.put_nat(n, w_task(t, rest))

def r_cause.failed(d: Wr.Dec<Hx.Reason>) -> Wr.Dec<Hx.Cause>:
  match d:
    case Wr.Got{r, s}:
      Wr.Got{Hx.CRunFailed{r}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_cause(d: Wr.Dec<Nat>) -> Wr.Dec<Hx.Cause>:
  match d:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{Hx.CAnswered{}, s}
        case 1n:
          Wr.Got{Hx.CCommandFailed{}, s}
        case 2n:
          Wr.Got{Hx.CGaveUp{}, s}
        case 3n:
          r_cause.failed(SpW.r_reason(Wr.get_nat(s)))
        case 4n:
          Wr.Got{Hx.CProviderError{}, s}
        case 5n:
          Wr.Got{Hx.CAborted{}, s}
        case 6n:
          Wr.Got{Hx.CUnfinished{}, s}
        case 7n:
          Wr.Got{Hx.CSlashFailed{}, s}
        case 8n:
          Wr.Got{Hx.CCompactionFailed{}, s}
        case 9n:
          Wr.Got{Hx.CBudgetLimited{}, s}
        case 10n:
          Wr.Got{Hx.CBudgetUnanswered{}, s}
        case 11n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def r_report(d: Wr.Dec<Nat>) -> Wr.Dec<Ht.Report>:
  match d:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{Ht.RUnasked{}, s}
        case 1n:
          Wr.Got{Ht.RDone{}, s}
        case 2n:
          Wr.Got{Ht.RLeft{}, s}
        case 3n:
          Wr.Got{Ht.RUnjudged{}, s}
        case 4n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def r_task.report(c: Hx.Cause, a: Bool, d: Wr.Dec<Ht.Report>) -> Wr.Dec<Ht.Facts>:
  match d:
    case Wr.Got{r, s}:
      Wr.Got{Ht.Facts{c, a, r}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def r_task.acted(c: Hx.Cause, d: Wr.Dec<Bool>) -> Wr.Dec<Ht.Facts>:
  match d:
    case Wr.Got{a, s}:
      r_task.report(c, a, r_report(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def r_task.cause(d: Wr.Dec<Hx.Cause>) -> Wr.Dec<Ht.Facts>:
  match d:
    case Wr.Got{c, s}:
      r_task.acted(c, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def r_task(s: String) -> Wr.Dec<Ht.Facts>:
  r_task.cause(r_cause(Wr.get_nat(s)))
