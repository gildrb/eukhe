import Base
import ../../bend/verify.bend as V
import ../../spec/verified/verify.bend as S
import ../../laws/verify.bend as Verify
import ./base/act.bend as LA

def Verify.verify_record_writes_one(i, v, at, rev, slots, claimed, tries, j, has):
  LA.va.record_all(i, v, at, rev, slots, claimed, tries, j, has)
