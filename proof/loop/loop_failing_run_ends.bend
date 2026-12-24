import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_failing_run_ends(s, h, u, nr):
  LALoopHistory.lh.le_trans(S.submits(S.acts(h, s)), LALoopHistory.lh.pot(S.phase(s), S.fails(s)), Nat.sub(3n, S.fails(s)),
    LALoopHistory.lh.fail_hist(h, s, u, nr),
    LALoopHistory.lh.pot_le(S.phase(s), S.fails(s)))
