import Base
import ../../laws/infer_threshold.bend as InferThreshold
import ./base.bend as LAThreshold

def InferThreshold.infer_threshold_limit_at(w, r, t):
  LAThreshold.gt.above(w, r, t)
