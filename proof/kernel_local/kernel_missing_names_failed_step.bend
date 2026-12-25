import Base
import ../base/logic/logic.bend as Logic
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal

def pk.missing_names_failed_step(uv: Bool, python: Bool, env: Bool, absent: {Bool.and(uv, Bool.and(python, env)) == False{} : Bool}) -> {KL.answer(KL.Python{}, KL.start(uv, python, env, False{})) == KL.NamesFailed{} : KL.Answer}:
  match uv python env:
    case True{} True{} True{}:
      Logic.absurd_true({KL.answer(KL.Python{}, KL.Up{}) == KL.NamesFailed{} : KL.Answer}, absent)
    case True{} True{} False{}:
      {==}
    case True{} False{} True{}:
      {==}
    case True{} False{} False{}:
      {==}
    case False{} True{} True{}:
      {==}
    case False{} True{} False{}:
      {==}
    case False{} False{} True{}:
      {==}
    case False{} False{} False{}:
      {==}

def KernelLocal.kernel_missing_names_failed_step(uv, python, env, absent):
  pk.missing_names_failed_step(uv, python, env, absent)
