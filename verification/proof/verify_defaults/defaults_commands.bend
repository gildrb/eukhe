import Base
import ../../laws/verify_defaults.bend as Laws
import ../verify/base/label.bend as Label

def Laws.defaults_commands(assigned, changed, trusted, discovered):
  match assigned changed trusted discovered:
    case True{} False{} _ _:
      Label.vl.and_false(Bool.and(trusted, discovered))
    case True{} True{} _ _:
      Label.vl.and_false(Bool.and(trusted, discovered))
    case False{} False{} _ _:
      Label.vl.and_false(Bool.and(trusted, discovered))
    case False{} True{} False{} _:
      {==}
    case False{} True{} True{} False{}:
      {==}
    case False{} True{} True{} True{}:
      {==}
