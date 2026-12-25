import Base
import ../../bend/path_policy.bend as Pp
import ../../bend/tools.bend as Tl
import ../../laws/path_own.bend as PathOwn
import ../path_policy/path_protected_has_cause.bend as PPathProtectedHasCause
import ./base.bend as LA

def PathOwn.path_own_dir_only(p, at, c, own):
  PPathProtectedHasCause.phc.dir(at, p, LA.po.hit(Bool.or(Tl.ids.eq(at, p), Pp.parent_is(at, p)), c, own))
