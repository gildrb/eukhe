import Base
import ../../laws/child/model.bend as Child
import ../base/child.bend as LChild

def Child.child_stalls_in_time(cfg, w, h, hs, long):
  LChild.pc.stalls_in_time(cfg, w, h, hs, long)
