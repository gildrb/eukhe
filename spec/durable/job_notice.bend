import Base
import ../../bend/job_notice.bend as N

def by_agent(by: N.Stopper) -> Bool:
  match by:
    case N.NoStop{}:
      False{}
    case N.AgentStop{}:
      True{}
    case N.UserStop{}:
      False{}
    case N.InterruptStop{}:
      False{}

def knows(by: N.Stopper, taken: Bool) -> Bool:
  Bool.or(by_agent(by), taken)

def of_news(known: Bool) -> N.Notice:
  match known:
    case True{}:
      N.Drops{}
    case False{}:
      N.Wakes{}

def notice(by: N.Stopper, taken: Bool) -> N.Notice:
  of_news(knows(by, taken))
