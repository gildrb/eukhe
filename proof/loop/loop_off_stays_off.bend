import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_off_stays_off(s, h, off, ne):
  LALoopHistory.lh.off_hist(h, s, off, ne)
