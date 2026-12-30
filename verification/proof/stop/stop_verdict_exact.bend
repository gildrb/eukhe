import Base
import ../../bend/stop.bend as S
import ./base.bend as LA
import ../../laws/stop.bend as Stop

def Stop.stop_verdict_exact(d, f):
  LA.stb.verdict(d, f)
