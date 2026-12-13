# eukhe: the proof of LAW kernel_setup_ends_started

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_setup_ends_started(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KL.acts.ends_started(KL.plan(has_uv, has_python, has_env)) == True{} : Bool},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
