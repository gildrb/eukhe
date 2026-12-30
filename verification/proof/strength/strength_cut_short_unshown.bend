import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/headless_task.bend as Ht
import ../../spec/verified/verify.bend as SV
import ../../spec/verified/strength.bend as S
import ../../laws/strength.bend as Strength
import ./base/model.bend as LS

def Strength.strength_cut_short_unshown(pct, c, n, p, now, short):
  %LS.sv.eq_refl(now) : {St.strength.on(_, 1n+pct, c, n, p) == St.Unshown{} : St.Strength}
  %LS.sg.lt_not_le(n, p, short) : {St.strength.full(_, 1n+pct, c, n) == St.Unshown{} : St.Strength}
  {==}
