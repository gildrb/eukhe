import Base
import ../../laws/semver.bend as Semver
import ./base.bend as LASemver

def Semver.semver_next_in_series(s, tags):
  LASemver.ps.series_next(s, tags)
