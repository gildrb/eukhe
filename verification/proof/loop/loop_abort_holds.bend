import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_abort_holds(s, h, u):
  LALoopHistory.lh.abort_hist(s, h, u)
