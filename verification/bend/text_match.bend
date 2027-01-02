import Base

type Count is Data:
  Absent{}
  Single{}
  Multiple{}

type Choice is Data:
  Abstain{}
  Exact{}
  Alternate{}

def choose(exact: Count, alternate: Count) -> Choice:
  match exact alternate:
    case Single{} _:
      Exact{}
    case Absent{} Single{}:
      Alternate{}
    case _ _:
      Abstain{}
