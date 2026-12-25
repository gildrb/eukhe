import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/headless_task.bend as Ht
import ../../spec/verified/verify.bend as SV
import ../../spec/verified/strength.bend as S
import ../../laws/strength.bend as Strength
import ./base/model.bend as LS

def Strength.strength_nothing_to_break_weak(pct, c, now):
  %LS.sv.eq_refl(now) : {St.strength.on(_, 1n+pct, c, 0n, 0n) == St.Weak{} : St.Strength}
  {==}
