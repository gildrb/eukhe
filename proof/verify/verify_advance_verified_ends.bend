import Base
import ../../bend/verify.bend as V
import ../../spec/verified/verify.bend as S
import ../../laws/verify.bend as Verify
import ./base/act.bend as LA
import ./verify_label_is_spec.bend as PLabel

def Verify.verify_advance_verified_ends(conf, now, cap, rev, slots, tries, l, ok, all):
  LA.va.advance_ok(conf, now, cap, rev, slots, tries, l, ok, all, Verify.verify_label_is_spec(conf, now, slots))
