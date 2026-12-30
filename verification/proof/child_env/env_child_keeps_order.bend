import Base
import ../../bend/child_env.bend as Env
import ../../laws/child_env.bend as ChildEnv
import ./base/names.bend as LN

def ChildEnv.env_child_keeps_order(reg, keep, base, over):
  (LN.pcn.mask(reg, keep, Env.merge(base, over)), LN.pcn.pick_keep(reg, keep, Env.merge(base, over)))
