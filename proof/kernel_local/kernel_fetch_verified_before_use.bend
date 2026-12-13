# eukhe: the proof of LAW kernel_fetch_verified_before_use

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_fetch_verified_before_use(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KL.acts.verified(KL.plan(has_uv, has_python, has_env)) == True{} : Bool},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
