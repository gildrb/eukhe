import Base

type Defaults is Data:
  Keep{}
  Intent{}
  Test{}

def defaults(assigned: Bool, changed: Bool, trusted: Bool, discovered: Bool) -> Defaults:
  match assigned changed trusted discovered:
    case True{} _ _ _:
      Keep{}
    case False{} False{} _ _:
      Keep{}
    case False{} True{} True{} True{}:
      Test{}
    case False{} True{} _ _:
      Intent{}
