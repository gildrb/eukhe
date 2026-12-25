import Base

type Stopper is Data:
  NoStop{}
  AgentStop{}
  UserStop{}
  InterruptStop{}

type Notice is Data:
  Drops{}
  Wakes{}

def notice.untaken(by: Stopper) -> Notice:
  match by:
    case NoStop{}:
      Wakes{}
    case AgentStop{}:
      Drops{}
    case UserStop{}:
      Wakes{}
    case InterruptStop{}:
      Wakes{}

def notice(by: Stopper, taken: Bool) -> Notice:
  match taken:
    case True{}:
      Drops{}
    case False{}:
      notice.untaken(by)
