import Base

type Standing is Data:
  NoGain{}
  UniqueGain{}
  TiedGain{}

type Observation is Data:
  SkipGain{}
  FirstGain{}
  CompareGain{order: Cmp}
  ConfirmGain{eligible: Bool}
  FinishBatch{}

type Action is Data:
  KeepGain{}
  ReplaceGain{}
  TieGain{}
  RejectGain{}
  ReportGain{}
  ConfirmLeader{}

def only_unique(s: Standing, action: Action) -> Action:
  match s:
    case UniqueGain{}:
      action
    case _:
      RejectGain{}

def first(s: Standing) -> Action:
  match s:
    case NoGain{}:
      ReplaceGain{}
    case _:
      RejectGain{}

def compare(s: Standing, order: Cmp) -> Action:
  match s:
    case NoGain{}:
      RejectGain{}
    case _:
      match order:
        case LT{}:
          KeepGain{}
        case EQ{}:
          TieGain{}
        case GT{}:
          ReplaceGain{}

def decide(s: Standing, observation: Observation) -> Action:
  match observation:
    case SkipGain{}:
      KeepGain{}
    case FirstGain{}:
      first(s)
    case CompareGain{order}:
      compare(s, order)
    case ConfirmGain{eligible}:
      match eligible:
        case True{}:
          only_unique(s, ReportGain{})
        case False{}:
          RejectGain{}
    case FinishBatch{}:
      only_unique(s, ConfirmLeader{})
