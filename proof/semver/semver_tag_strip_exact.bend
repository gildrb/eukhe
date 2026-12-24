import Base
import ../../bend/semver.bend as Sv
import ../../laws/semver.bend as Semver
import ./base/tag.bend as LASemverTag

def Semver.semver_tag_strip_exact(t, r, h):
  LASemverTag.pt.after_exact("eukhe-v", t, r, h)
