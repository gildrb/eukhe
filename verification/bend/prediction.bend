import Base

type FollowUp<-A: Data> is Data:
  NoFollowUp{}
  Blocked{}
  Adjacent{suffix: A}
  Model{suffix: A}

type WordHint<-A: Data> is Data:
  NoWord{}
  HistoryWord{suffix: A}
  DraftWord{suffix: A}

def select(-A: Data, followup: FollowUp<A>, phrase: Maybe<&2, A>, word: WordHint<A>) -> Maybe<&2, A>:
  match followup phrase word:
    case Blocked{} _ _:
      None{}
    case Adjacent{x} _ _:
      Some{x}
    case Model{x} _ _:
      Some{x}
    case NoFollowUp{} Some{x} _:
      Some{x}
    case NoFollowUp{} None{} HistoryWord{x}:
      Some{x}
    case NoFollowUp{} None{} DraftWord{x}:
      Some{x}
    case NoFollowUp{} None{} NoWord{}:
      None{}
