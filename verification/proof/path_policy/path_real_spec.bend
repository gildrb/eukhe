import Base
import ../../bend/path_policy.bend as Pp
import ../../laws/path_policy/spec.bend as PathPolicySpec
import ./base/spec.bend as LAPathPolicySpec

def PathPolicySpec.path_real_spec(ls, segs):
  LAPathPolicySpec.ps.go(Pp.max_links(), segs, ls, Nil{}, False{}, Pp.look.at(ls, segs, Nil{}), {==})
