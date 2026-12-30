import Base
import ../../laws/facts/model.bend as Facts

def Facts.facts_cap_needs_never_omits(caller, mm, win):
  match caller:
    case Some{x}:
      {==}
    case None{}:
      {==}
