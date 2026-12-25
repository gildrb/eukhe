import Base
import ../../bend/verify.bend as V
import ../../spec/verified/verify.bend as S
import ../../laws/verify.bend as Verify
import ./base/act.bend as LA
import ./verify_label_is_spec.bend as PLabel

def Verify.verify_success_needs_every_check(conf, now, cap, a, l, ok, said):
  match a:
    case V.Acc{rev, slots, claimed, tries}:
      match claimed:
        case True{}:
          LA.va.go_said(conf, V.due(now, slots, 0n), now, cap, rev, slots, tries, l, ok, said, Verify.verify_label_is_spec(conf, now, slots))
        case False{}:
          LA.va.absurd_rest(l, {S.label(conf, now, slots) == l : V.Label}, said)
