import Base
import ../../bend/dash_access.bend as Ac
import ../../laws/dash_access.bend as DashAccess
import ./base.bend as LA

def DashAccess.dash_access_host_spelled(a, al, ok):
  %Equal.sym(Ac.Authority, Ac.split(DashAccess.sp_spell(a)), Ac.HostPort{DashAccess.sp_name(a), DashAccess.sp_port(a)}, LA.dab.split_spell(a, ok)) : {Ac.host_allowed.of(_, al) == DashAccess.sp_named(DashAccess.sp_name(a), al) : Bool}
  LA.dab.named(DashAccess.sp_name(a), DashAccess.sp_port(a), al)
