import Base
import ../../bend/kernel_local.bend as KL
import ../../laws/kernel_local.bend as KernelLocal

def KernelLocal.kernel_offline_once_fetched(env):
  match env:
    case True{}:
      {==}
    case False{}:
      {==}
