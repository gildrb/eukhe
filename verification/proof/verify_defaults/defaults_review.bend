import Base
import ../../laws/verify_defaults.bend as Laws
import ../verify/base/label.bend as Label

def Laws.defaults_review(assigned, changed, trusted, discovered):
  match assigned changed trusted discovered:
    case True{} _ _ _:
      Label.vl.and_false(changed)
    case False{} False{} _ _:
      {==}
    case False{} True{} False{} _:
      {==}
    case False{} True{} True{} False{}:
      {==}
    case False{} True{} True{} True{}:
      {==}
