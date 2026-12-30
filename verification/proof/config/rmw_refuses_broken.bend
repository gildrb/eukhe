import Base
import ../../bend/config.bend as Cf
import ../../laws/config.bend as Config

def pcf.rmw_refuses_broken(e: Cf.Edit) -> {Cf.rmw(Cf.Broken{}, e) == Cf.Refused{} : Cf.Write}:
  {==}

def Config.rmw_refuses_broken(e):
  pcf.rmw_refuses_broken(e)
