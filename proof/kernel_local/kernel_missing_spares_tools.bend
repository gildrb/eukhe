import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal

def pk.missing_spares_tools(n: Nat, uv: Bool, python: Bool, env: Bool, ok: Bool) -> {KL.answer(KL.Other{n}, KL.start(uv, python, env, ok)) == KL.Ran{} : KL.Answer}:
  {==}

def KernelLocal.kernel_missing_spares_tools(n, uv, python, env, ok):
  pk.missing_spares_tools(n, uv, python, env, ok)
