import Base

type State is Data:
  NormalNone{}
  NormalDelete{}
  NormalYank{}
  InsertNone{}

type Command is Data:
  Escape{}
  InsertCommand{}
  StartDelete{}
  StartYank{}
  Motion{}
  Other{}

def step_delete(state: State) -> State:
  match state:
    case NormalNone{}:
      NormalDelete{}
    case InsertNone{}:
      InsertNone{}
    case NormalDelete{}:
      NormalNone{}
    case NormalYank{}:
      NormalNone{}

def step_yank(state: State) -> State:
  match state:
    case NormalNone{}:
      NormalYank{}
    case InsertNone{}:
      InsertNone{}
    case NormalDelete{}:
      NormalNone{}
    case NormalYank{}:
      NormalNone{}

def step_passive(state: State) -> State:
  match state:
    case InsertNone{}:
      InsertNone{}
    case NormalNone{}:
      NormalNone{}
    case NormalDelete{}:
      NormalNone{}
    case NormalYank{}:
      NormalNone{}

def step(state: State, command: Command) -> State:
  match command:
    case Escape{}:
      NormalNone{}
    case InsertCommand{}:
      InsertNone{}
    case StartDelete{}:
      step_delete(state)
    case StartYank{}:
      step_yank(state)
    case Motion{}:
      step_passive(state)
    case Other{}:
      step_passive(state)

def state_tag(state: State) -> Nat:
  match state:
    case NormalNone{}:
      0n
    case NormalDelete{}:
      1n
    case NormalYank{}:
      2n
    case InsertNone{}:
      3n

def command_tag(command: Command) -> Nat:
  match command:
    case Escape{}:
      0n
    case InsertCommand{}:
      1n
    case StartDelete{}:
      2n
    case StartYank{}:
      3n
    case Motion{}:
      4n
    case Other{}:
      5n

def state_of(tag: Nat) -> Maybe<&2, State>:
  match tag:
    case 0n:
      Some{NormalNone{}}
    case 1n:
      Some{NormalDelete{}}
    case 2n:
      Some{NormalYank{}}
    case 3n:
      Some{InsertNone{}}
    case 4n+p:
      None{}

def command_of(tag: Nat) -> Maybe<&2, Command>:
  match tag:
    case 0n:
      Some{Escape{}}
    case 1n:
      Some{InsertCommand{}}
    case 2n:
      Some{StartDelete{}}
    case 3n:
      Some{StartYank{}}
    case 4n:
      Some{Motion{}}
    case 5n:
      Some{Other{}}
    case 6n+p:
      None{}
