import Base
import ../../bend/verify.bend as V
import ../../spec/verified/verify.bend as S
import ../../laws/verify.bend as Verify
import ./base/label.bend as LL

def Verify.verify_exit_is_spec(base, now, slots):
  %LL.vl.holds(now, slots) : {V.exit.code(_, base) == S.exit(base, now, slots) : Nat}
  LL.vl.exit(S.all_confirmed(now, slots), base)
