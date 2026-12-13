# eukhe: the proof of LAW kernel_downloads_only_absent
#
# Each of the eight things a setup can find computes: the plan has a
# fetch exactly when the uv or the CPython is not there.

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_downloads_only_absent(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KL.acts.fetching(KL.plan(has_uv, has_python, has_env)) == Bool.not(Bool.and(has_uv, has_python)) : Bool},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
