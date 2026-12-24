import Base
import ../../bend/ffi_worker.bend as FWk
import ../../laws/worker.bend as Worker
import ./base/entry.bend as LAWorkerEntry

def Worker.worker_ffi_decides(r, h):
  Equal.trans(String, FWk.ffi(Worker.wk_spell_req(r, "")), FWk.ffi.run(r), Worker.wk_spell_reply(r), LAWorkerEntry.we_spelled(r, "", h), LAWorkerEntry.we_run(r))
