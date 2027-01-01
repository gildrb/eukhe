import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ../../bend/headless_task.bend as Ht
import ../../spec/verified/verify.bend as SV
import ../../spec/verified/strength.bend as S
import ../../spec/verified/attack.bend as SA
import ../../laws/attack.bend as Attack
import ../strength/base/model.bend as LS
import ./base/model.bend as LA

def Attack.attack_unrun_changes_nothing(now, gs, pre, post):
  %LA.am.survived_unrun(pre, post) : {At.certified(now, gs, List.append(&2, At.Outcome, pre, At.Unrun{} <> post)) == Bool.and(Bool.not(_), St.certified(now, gs)) : Bool}
  {==}
