import Base
import ../../bend/ffi_replace.bend as FRp
import ../../laws/replace.bend as Replace
import ./base.bend as LAReplace

def Replace.replace_ffi_relation_spelled(c, d, same, f):
  LAReplace.rfe.ffi(FRp.ReqRelation{c, d, same}, f)
