import Base
import ../../bend/worker.bend as Wk
import ../../laws/worker/forward.bend as WorkerForward
import ./base.bend as LAWorker

def WorkerForward.forward_cursor_largest(c, ms, note):
  +sel = Wk.after(c, ms)
  LAWorker.wb_and_tt(WorkerForward.fw_all_le(c <> Wk.seqs(sel), Wk.top(sel, c)), WorkerForward.fw_in(Wk.top(sel, c), c <> Wk.seqs(sel)), LAWorker.wb_top_bound(sel, c), LAWorker.wb_top_in(sel, c))
