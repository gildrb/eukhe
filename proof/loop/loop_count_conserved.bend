import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_count_conserved(s, h, n, hl, ne):
  %hl : {S.left(S.after(h, s)) == LALoopHistory.lh.spend(S.submits(S.acts(h, s)), _) : Maybe<&2, Nat>}
  LALoopHistory.lh.left_hist(h, s, ne)
