import Base
import ../../bend/semver.bend as Sv
import ../../laws/semver.bend as Semver
import ./base/tag.bend as LASemverTag

def Semver.semver_tag_strip_spelled(r):
  LASemverTag.pt.after_spelled("eukhe-v", r)
