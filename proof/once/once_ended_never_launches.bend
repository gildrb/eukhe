import Base
import ../../bend/once.bend as O
import ../../laws/once.bend as Once
import ../../spec/once/life.bend as S
import ./base.bend as LA
import ./base/world_late.bend as LW

def Once.once_ended_never_launches(p, es):
  LA.ob.eq_zero(S.late(Once.wd_run(es, S.w0(), p)), LA.ob.mp(LW.ot.inv(Once.wd_run(es, S.w0(), p)), Nat.is_eq(S.late(Once.wd_run(es, S.w0(), p)), 0n), LW.ot.run(es, S.w0(), p, {==}), LW.ot.outw(Once.wd_run(es, S.w0(), p))))
