import Base

type Decision is Data:
  FreezeTrial{}
  ScreenTrial{}
  StaleTrial{}
  DriftTrial{}

def decide(rules: Bool, source: Bool, batch: Bool, pinned: Bool) -> Decision:
  match rules:
    case False{}:
      DriftTrial{}
    case True{}:
      match source:
        case False{}:
          DriftTrial{}
        case True{}:
          match batch pinned:
            case False{} _:
              FreezeTrial{}
            case True{} False{}:
              StaleTrial{}
            case True{} True{}:
              ScreenTrial{}
