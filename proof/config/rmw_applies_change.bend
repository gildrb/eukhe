import Base
import ../../bend/config.bend as Cf
import ../../laws/config.bend as Config
import ./base/config.bend as LA

def Config.rmw_applies_change(d, k, v):
  LA.pcf.set_hit(d, k, v)
