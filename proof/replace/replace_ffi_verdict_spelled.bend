import Base
import ../../bend/ffi_replace.bend as FRp
import ../../laws/replace.bend as Replace
import ./base.bend as LAReplace

def Replace.replace_ffi_verdict_spelled(c, d, same, k, f):
  LAReplace.rfe.ffi(FRp.ReqVerdict{c, d, same, k}, f)
