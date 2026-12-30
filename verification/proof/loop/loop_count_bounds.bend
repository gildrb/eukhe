import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_count_bounds(s, h, n, hl, u):
  %hl : {LALoopHistory.lh.fits(S.submits(S.acts(h, s)), _) == True{} : Bool}
  LALoopHistory.lh.cnt_hist(h, s, u)
