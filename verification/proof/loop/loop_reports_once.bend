import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ./base/history.bend as LALoopHistory

def LoopHistory.loop_reports_once(s, h, ne):
  LALoopHistory.lh.le_trans(S.reports(S.acts(h, s)), S.one_if(S.is_on(S.phase(s))), 1n,
    LALoopHistory.lh.rep_hist(h, s, ne),
    LALoopHistory.lh.one_if_le(S.is_on(S.phase(s))))
