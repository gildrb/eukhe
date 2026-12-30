import Base
import ./wire.bend as W
import ./headless_exit.bend as Hx
import ./ffi_headless_exit.bend as FHx
import ./headless_task.bend as Ht

def get_cause.failed(d: W.Dec<Hx.Reason>) -> W.Dec<Hx.Cause>:
  match d:
    case W.Got{r, s}:
      W.Got{Hx.CRunFailed{r}, s}
    case W.Bad{}:
      W.Bad{}

def get_cause(r: W.Dec<Nat>) -> W.Dec<Hx.Cause>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          W.Got{Hx.CAnswered{}, s}
        case 1n:
          W.Got{Hx.CCommandFailed{}, s}
        case 2n:
          W.Got{Hx.CGaveUp{}, s}
        case 3n:
          get_cause.failed(FHx.get_reason(W.get_nat(s)))
        case 4n:
          W.Got{Hx.CProviderError{}, s}
        case 5n:
          W.Got{Hx.CAborted{}, s}
        case 6n:
          W.Got{Hx.CUnfinished{}, s}
        case 7n:
          W.Got{Hx.CSlashFailed{}, s}
        case 8n:
          W.Got{Hx.CCompactionFailed{}, s}
        case 9n:
          W.Got{Hx.CBudgetLimited{}, s}
        case 10n:
          W.Got{Hx.CBudgetUnanswered{}, s}
        case 11n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_report(r: W.Dec<Nat>) -> W.Dec<Ht.Report>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          W.Got{Ht.RUnasked{}, s}
        case 1n:
          W.Got{Ht.RDone{}, s}
        case 2n:
          W.Got{Ht.RLeft{}, s}
        case 3n:
          W.Got{Ht.RUnjudged{}, s}
        case 4n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_facts.report(c: Hx.Cause, a: Bool, d: W.Dec<Ht.Report>) -> W.Dec<Ht.Facts>:
  match d:
    case W.Got{r, s}:
      W.Got{Ht.Facts{c, a, r}, s}
    case W.Bad{}:
      W.Bad{}

def get_facts.acted(c: Hx.Cause, d: W.Dec<Bool>) -> W.Dec<Ht.Facts>:
  match d:
    case W.Got{a, s}:
      get_facts.report(c, a, get_report(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_facts.cause(d: W.Dec<Hx.Cause>) -> W.Dec<Ht.Facts>:
  match d:
    case W.Got{c, s}:
      get_facts.acted(c, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_facts(s: String) -> W.Dec<Ht.Facts>:
  get_facts.cause(get_cause(W.get_nat(s)))

def put_task(t: Ht.Task, rest: String) -> String:
  match t:
    case Ht.Stands{}:
      W.put_nat(0n, rest)
    case Ht.Incomplete{}:
      W.put_nat(1n, rest)
    case Ht.Unjudged{}:
      W.put_nat(2n, rest)
    case Ht.Ask{}:
      W.put_nat(3n, rest)

def put_verdict(v: Ht.Verdict, rest: String) -> String:
  match v:
    case Ht.Verdict{n, t}:
      W.put_nat(n, put_task(t, rest))

def ffi.done(f: Ht.Facts, end: Bool) -> String:
  match end:
    case True{}:
      put_verdict(Ht.decide(f), "")
    case False{}:
      W.err("headless_task: malformed request")

def ffi.got(r: W.Dec<Ht.Facts>) -> String:
  match r:
    case W.Got{f, +s}:
      ffi.done(f, W.end(s))
    case W.Bad{}:
      W.err("headless_task: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_facts(input))
