import Base
import ../../bend/owner.bend as O
import ../../laws/owner.bend as L

def L.owner_restart_landed_adopts(kind, mode, stored, current, clean):
  match kind:
    case O.KindWrite{}:
      {==}
    case O.KindEdit{}:
      {==}
    case O.KindGit{}:
      {==}
    case O.KindJob{}:
      {==}
    case O.KindSpawn{}:
      {==}
    case O.KindQueue{}:
      {==}
