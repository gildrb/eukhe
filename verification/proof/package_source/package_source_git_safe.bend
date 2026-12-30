import Base
import ../../bend/package_source.bend as Ps
import ../../bend/gateway_answer.bend as Ga
import ../../laws/package_source/model.bend as PackageSource
import ../base/staging.bend as LStg
import ./base.bend as LA

def PackageSource.package_source_git_safe(s, g, got):
  %got : {LA.psb.ans_ok(_) == True{} : Bool}
  LA.psb.git(s)
