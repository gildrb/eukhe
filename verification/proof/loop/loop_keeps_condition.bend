import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_keeps_condition(s, h, ne):
  LALoopHistory.lh.cond_hist(h, s, ne)
