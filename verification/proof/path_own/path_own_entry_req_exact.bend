import Base
import ../../bend/ffi_path_own.bend as FPo
import ../../bend/wire.bend as Wr
import ../../laws/path_own.bend as PathOwn
import ./path_own_entry_exact.bend as PPox

def PathOwn.path_own_entry_req_exact(s, q, rest, h):
  %h : PPox.pox.Q(s, _)
  PPox.pox.rules(s, FPo.get_ns(s), {==})
