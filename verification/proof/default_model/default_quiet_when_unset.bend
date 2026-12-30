import Base
import ../../bend/default_model.bend as Dm
import ../../laws/default_model.bend as DefaultModel

def pdm.default_quiet_when_unset(cat: Bool, key: Bool, out: Bool, next: Dm.Next) -> {Dm.Session.notes(Dm.open(Dm.resolve(Dm.In{Dm.NoDefault{}, cat, key, out, next}))) == Nil{} : List<&2, Dm.Key>}:
  match next:
    case Dm.NoNext{}:
      {==}
    case Dm.Next{n}:
      {==}

def pcf.default_quiet_when_unset(cat: Bool, key: Bool, out: Bool, next: Dm.Next) -> {Dm.Session.notes(Dm.open(Dm.resolve(Dm.In{Dm.NoDefault{}, cat, key, out, next}))) == Nil{} : List<&2, Dm.Key>}:
  pdm.default_quiet_when_unset(cat, key, out, next)

def DefaultModel.default_quiet_when_unset(cat, key, out, next):
  pcf.default_quiet_when_unset(cat, key, out, next)
