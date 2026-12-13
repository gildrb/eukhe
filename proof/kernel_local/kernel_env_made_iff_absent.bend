# eukhe: the proof of LAW kernel_env_made_iff_absent

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_env_made_iff_absent(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KL.acts.makes_env(KL.plan(has_uv, has_python, has_env)) == Bool.not(has_env) : Bool},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
