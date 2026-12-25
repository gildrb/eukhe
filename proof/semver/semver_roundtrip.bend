import Base
import ../../laws/semver.bend as Semver
import ./base.bend as LA

def Semver.semver_roundtrip(v):
  LA.ps.roundtrip(v)
