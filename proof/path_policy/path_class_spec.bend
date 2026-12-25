import Base
import ../../bend/path_policy.bend as Pp
import ../../laws/path_policy/spec.bend as PathPolicySpec
import ./base/spec.bend as LAPathPolicySpec

def PathPolicySpec.path_class_spec(pol, r):
  match pol r:
    case Pp.Pol{+ro, +ru, +se} Pp.Res{+at, l}:
      LAPathPolicySpec.ps.class(ro, ru, se, at, l)
