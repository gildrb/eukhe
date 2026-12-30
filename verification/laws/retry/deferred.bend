import Base
import ../../bend/retry.bend as R

def rs.step.act(s: R.Step) -> R.Act:
  match s:
    case R.Step{act, job}:
      act

def rs.step.job(s: R.Step) -> R.Job:
  match s:
    case R.Step{act, job}:
      job

def rs.sent(a: R.Act) -> Bool:
  match a:
    case R.Send{}:
      True{}
    case R.Poll{}:
      False{}
    case R.Cancel{}:
      False{}
    case R.Settle{}:
      False{}
    case R.Quit{}:
      False{}

def rs.polled(a: R.Act) -> Bool:
  match a:
    case R.Send{}:
      False{}
    case R.Poll{}:
      True{}
    case R.Cancel{}:
      False{}
    case R.Settle{}:
      False{}
    case R.Quit{}:
      False{}

def rs.quits(a: R.Act) -> Bool:
  match a:
    case R.Send{}:
      False{}
    case R.Poll{}:
      False{}
    case R.Cancel{}:
      False{}
    case R.Settle{}:
      False{}
    case R.Quit{}:
      True{}

def rs.live(j: R.Job) -> Bool:
  match j:
    case R.NoJob{}:
      False{}
    case R.Live{failed, left}:
      True{}

def rs.time(+budget: Nat, j: R.Job) -> Nat:
  match j:
    case R.NoJob{}:
      budget
    case R.Live{failed, left}:
      left

def rs.failed(s: R.Step) -> Nat:
  match s:
    case R.Step{act, job}:
      match job:
        case R.NoJob{}:
          0n
        case R.Live{failed, left}:
          failed

def rs.gap(g: R.Got) -> Nat:
  match g:
    case R.Answer{}:
      0n
    case R.Later{gap}:
      gap
    case R.Broke{r, gap}:
      gap

def rs.charged(s: R.Step, +before: Nat, +gap: Nat) -> Bool:
  match s:
    case R.Step{act, job}:
      match act:
        case R.Poll{}:
          match job:
            case R.NoJob{}:
              False{}
            case R.Live{failed, left}:
              Nat.is_eq(left, Nat.sub(before, 1n+gap))
        case R.Send{}:
          True{}
        case R.Cancel{}:
          True{}
        case R.Settle{}:
          True{}
        case R.Quit{}:
          True{}

law deferred_pays_once:
  for fails: Nat
  for budget: Nat
  for failed: Nat
  for left: Nat
  for g: R.Got
  {rs.sent(rs.step.act(R.step(fails, budget, R.Live{failed, left}, g))) == False{} : Bool}

law deferred_bounded_in_time:
  for fails: Nat
  for budget: Nat
  for job: R.Job
  for g: R.Got
  for none: {rs.time(budget, job) == 0n : Nat}
  {rs.polled(rs.step.act(R.step(fails, budget, job, g))) == False{} : Bool}

law deferred_poll_charged:
  for fails: Nat
  for budget: Nat
  for job: R.Job
  for g: R.Got
  {rs.charged(R.step(fails, budget, job, g), rs.time(budget, job), rs.gap(g)) == True{} : Bool}

law deferred_answer_settles:
  for fails: Nat
  for budget: Nat
  for job: R.Job
  {R.step(fails, budget, job, R.Answer{}) == R.Step{R.Settle{}, R.NoJob{}} : R.Step}

law deferred_failed_poll_cancels:
  for fails: Nat
  for budget: Nat
  for failed: Nat
  for left: Nat
  for r: Bool
  for gap: Nat
  for stop: {Bool.or(Bool.not(r), Bool.or(Nat.is_le(fails, failed), Nat.is_eq(left, 0n))) == True{} : Bool}
  {R.step(fails, budget, R.Live{failed, left}, R.Broke{r, gap}) == R.Step{R.Cancel{}, R.NoJob{}} : R.Step}

law deferred_failed_poll_repolls:
  for fails: Nat
  for budget: Nat
  for failed: Nat
  for left: Nat
  for gap: Nat
  for below: {Nat.is_lt(failed, fails) == True{} : Bool}
  for live: {Nat.is_gt(left, 0n) == True{} : Bool}
  {rs.polled(rs.step.act(R.step(fails, budget, R.Live{failed, left}, R.Broke{True{}, gap}))) == True{} : Bool} & {rs.failed(R.step(fails, budget, R.Live{failed, left}, R.Broke{True{}, gap})) == 1n+failed : Nat}

law deferred_reply_polls:
  for fails: Nat
  for budget: Nat
  for job: R.Job
  for gap: Nat
  for some: {Nat.is_gt(rs.time(budget, job), 0n) == True{} : Bool}
  {rs.polled(rs.step.act(R.step(fails, budget, job, R.Later{gap}))) == True{} : Bool} & {rs.failed(R.step(fails, budget, job, R.Later{gap})) == 0n : Nat}

law deferred_deadline_cancels:
  for fails: Nat
  for budget: Nat
  for job: R.Job
  for gap: Nat
  for none: {rs.time(budget, job) == 0n : Nat}
  {R.step(fails, budget, job, R.Later{gap}) == R.Step{R.Cancel{}, R.NoJob{}} : R.Step}

law deferred_fresh_failure:
  for fails: Nat
  for budget: Nat
  for r: Bool
  for gap: Nat
  {rs.sent(rs.step.act(R.step(fails, budget, R.NoJob{}, R.Broke{r, gap}))) == r : Bool} & {rs.quits(rs.step.act(R.step(fails, budget, R.NoJob{}, R.Broke{r, gap}))) == Bool.not(r) : Bool} & {rs.live(rs.step.job(R.step(fails, budget, R.NoJob{}, R.Broke{r, gap}))) == False{} : Bool}
