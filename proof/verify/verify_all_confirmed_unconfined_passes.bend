import Base
import ../../bend/verify.bend as V
import ../../laws/verify.bend as Verify
import ./base/label.bend as LL

def Verify.verify_all_confirmed_unconfined_passes(now, n):
  %LL.vl.pass_unrefuted(now, 1n+n) : {V.label.of(False{}, _, Bool.and(True{}, V.holds(now, Verify.sp_all_pass(1n+n, now)))) == V.Passed{} : V.Label}
  %LL.vl.pass_holds(now, 1n+n) : {V.label.of(False{}, False{}, _) == V.Passed{} : V.Label}
  {==}
