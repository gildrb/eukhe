import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/judged.bend as LALoopJudged

def Loop.loop_resends_body(s, e, h):
  %h : LALoopJudged.lj.If(_, {S.does(s, e) == Lp.Submit{1n+S.iter(s), S.body(s)} : Lp.Act})
  LALoopJudged.lj.resends(e, s)
