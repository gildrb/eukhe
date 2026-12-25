import Base
import ../../bend/config.bend as Cf
import ../../laws/config.bend as Config
import ../../spec/settings/config_rules.bend as CR
import ./base/config.bend as LA

def Config.save_exact(loaded, r, k, v):
  match r:
    case Cf.Missing{}:
      {==}
    case Cf.Parsed{+d}:
      %LA.pcf.set_spec(d, k, v) : {Cf.Wrote{Cf.set(d, k, v)} == Cf.Wrote{_} : Cf.Write}
      {==}
    case Cf.Broken{}:
      {==}
