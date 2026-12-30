import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ../../laws/verify.bend as Verify
import ../../laws/attack.bend as Attack
import ../verify/base/label.bend as LL
import ../verify/verify_refuted_check_fails.bend as Failed

def refuted.label(+now: Nat, conf: Bool, +pre: List<&2, V.Slot>, +post: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>) -> {At.label(V.label(conf, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post)), now, gs, os) == St.Failed{} : St.Label}:
  %Equal.sym(V.Label, V.label(conf, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post)), V.Failed{}, Verify.verify_refuted_check_fails(conf, now, pre, post)) : {At.label(_, now, gs, os) == St.Failed{} : St.Label}
  {==}

def refuted.exit(+now: Nat, +base: Nat, +pre: List<&2, V.Slot>, +post: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>) -> {At.exit(base, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post), gs, os) == Nat.max(base, 1n) : Nat}:
  %LL.vl.holds_around(now, pre, V.Judged{V.Refuted{}, now}, post, {==}) : {At.exit.held(_, base, now, Verify.sp_around(pre, V.Judged{V.Refuted{}, now}, post), gs, os) == Nat.max(base, 1n) : Nat}
  LL.vl.exit(False{}, base)

def Attack.attack_refutation_result(now, base, conf, pre, post, gs, os):
  (refuted.label(now, conf, pre, post, gs, os), refuted.exit(now, base, pre, post, gs, os))
