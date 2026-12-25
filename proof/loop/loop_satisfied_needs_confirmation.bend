import Base
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/judged.bend as LALoopJudged

def Loop.loop_satisfied_needs_confirmation(s, e, h):
  %h : LALoopJudged.lj.If(_, {S.confirms(s, e) == True{} : Bool})
  LALoopJudged.lj.sat(e, s)
