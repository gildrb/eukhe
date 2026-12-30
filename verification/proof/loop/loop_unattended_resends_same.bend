import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_unattended_resends_same(s, h, u):
  LALoopHistory.lh.same_hist(h, s, u)
