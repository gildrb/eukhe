# eukhe: the proof of LAW kernel_python_fetched_iff_absent

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_python_fetched_iff_absent(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KL.acts.fetches_python(KL.plan(has_uv, has_python, has_env)) == Bool.not(has_python) : Bool},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
