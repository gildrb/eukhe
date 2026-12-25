import Base
import ../../bend/config.bend as Cf
import ../../laws/config.bend as Config
import ./base/config.bend as LA

def Config.trust_classify_exact(p):
  LA.pcf.classify(p)
