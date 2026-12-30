import Base
import ../../bend/cvar.bend as Cv
import ../../laws/cvar/whole.bend as CvarWhole
import ./base/whole.bend as LW

def CvarWhole.cvar_registry_sublist(xs):
  LW.wh.reg(xs, Nil{})
