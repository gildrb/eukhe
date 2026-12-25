import Base
import ../../laws/worker.bend as Worker
import ./base/entry.bend as LAWorkerEntry

def Worker.worker_ffi_st_reads_spelled(x, rest, h):
  LAWorkerEntry.wr_st(x, rest, h)
