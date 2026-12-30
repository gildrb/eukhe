import Base
import ../../bend/ffi_loop.bend as FLp
import ../../laws/loop/entry.bend as LoopEntry
import ./base/entry.bend as LALoopEntry

def LoopEntry.loop_ffi_decides(r, h):
  Equal.trans(String, FLp.ffi(LoopEntry.lp_spell_req(r, "")), FLp.ffi.run(r), LoopEntry.lp_spell_reply(r), LALoopEntry.le.spelled(r, "", h), LALoopEntry.le.run(r))
