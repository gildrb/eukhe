import Base
import ../../laws/loop/entry.bend as LoopEntry
import ./base/entry.bend as LALoopEntry

def LoopEntry.loop_ffi_st_reads_spelled(s, rest, h):
  LALoopEntry.le.r_st(s, rest, h)
