# eukhe: the proof of LAW kernel_plan_read_by_rust
#
# Eight closed cases (uv x CPython x env there or not): Rust's reader
# computes on each plan.

import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal
import ./base.bend as Setup

def KernelLocal.kernel_plan_read_by_rust(uv, python, env):
  Setup.kl.setup(
    has_uv => has_python => has_env => {KernelLocal.kl_rust_steps(KL.plan(has_uv, has_python, has_env)) == Some{KernelLocal.kl_steps(has_uv, has_python, has_env)} : Maybe<&2, List<&2, KernelLocal.KlStep>>},
    uv, python, env,
    {==}, {==}, {==}, {==},
    {==}, {==}, {==}, {==},
  )
