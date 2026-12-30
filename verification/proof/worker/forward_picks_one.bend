import Base
import ../../bend/worker.bend as Wk
import ../../laws/worker/forward.bend as WorkerForward
import ./base.bend as LAWorker

def WorkerForward.forward_picks_one(c, q, t, note):
  LAWorker.wb_one(Nat.is_lt(c, q), q, t)
