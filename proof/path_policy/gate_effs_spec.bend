import Base
import ../../laws/path_policy/spec.bend as PathPolicySpec
import ./base/spec.bend as LAPathPolicySpec

def PathPolicySpec.gate_effs_spec(c, a):
  LAPathPolicySpec.ps.effs(c, a)
