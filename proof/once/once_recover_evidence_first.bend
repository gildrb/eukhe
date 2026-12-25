import Base
import ../../bend/once.bend as O
import ../../laws/once.bend as Once

def Once.once_recover_evidence_first(again, m, p, s, q):
  match m:
    case O.Resume{}:
      ({==}, {==})
    case O.Stop{}:
      ({==}, {==})
