import Base

type Ev is Data:
  Report{}
  End{threw: Bool, aborted: Bool}

type How is Data:
  Finished{}
  Failed{}
  Cancelled{}

type Act is Data:
  Keep{}
  Refuse{}
  Settle{how: How}
  Late{}

type Rec is Data:
  Began{}
  Cleared{}

type C is Data:
  Taking{}
  Ended{}

def how(threw: Bool, aborted: Bool) -> How:
  match threw:
    case False{}:
      Finished{}
    case True{}:
      match aborted:
        case True{}:
          Cancelled{}
        case False{}:
          Failed{}

def open(first: Bool) -> C & Rec:
  match first:
    case True{}:
      (Taking{}, Began{})
    case False{}:
      (Taking{}, Cleared{})

def step(c: C, e: Ev) -> C & Act:
  match c:
    case Taking{}:
      match e:
        case Report{}:
          (Taking{}, Keep{})
        case End{t, a}:
          (Ended{}, Settle{how(t, a)})
    case Ended{}:
      match e:
        case Report{}:
          (Ended{}, Refuse{})
        case End{t, a}:
          (Ended{}, Late{})

type Replay is Data:
  Safe{}
  Unsafe{}

type Now is Data:
  Gone{}
  Offered{r: Replay}

type Gate is Data:
  Enter{found: Bool, tool: Now}
  Recover{found: Bool, stored: Replay, tool: Now}
  Stop{found: Bool, restart: Bool, intent: Bool}

type Go is Data:
  Run{}
  Missing{}
  Unavailable{}
  Rerun{}
  Interrupted{}
  Aborted{}
  Abandoned{}

def gate.enter(tool: Now) -> Go:
  match tool:
    case Gone{}:
      Unavailable{}
    case Offered{r}:
      Run{}

def gate.now(tool: Now) -> Go:
  match tool:
    case Gone{}:
      Interrupted{}
    case Offered{r}:
      match r:
        case Safe{}:
          Rerun{}
        case Unsafe{}:
          Interrupted{}

def gate.recover(stored: Replay, tool: Now) -> Go:
  match stored:
    case Safe{}:
      gate.now(tool)
    case Unsafe{}:
      Interrupted{}

def gate.stop(restart: Bool, intent: Bool) -> Go:
  match restart:
    case False{}:
      Aborted{}
    case True{}:
      match intent:
        case True{}:
          Interrupted{}
        case False{}:
          Abandoned{}

def gate(q: Gate) -> Go:
  match q:
    case Enter{found, tool}:
      match found:
        case True{}:
          gate.enter(tool)
        case False{}:
          Missing{}
    case Recover{found, stored, tool}:
      match found:
        case True{}:
          gate.recover(stored, tool)
        case False{}:
          Missing{}
    case Stop{found, restart, intent}:
      match found:
        case True{}:
          gate.stop(restart, intent)
        case False{}:
          Missing{}
