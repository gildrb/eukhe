import Base
import ../../bend/ffi_arg_repair.bend as FAr
import ../../laws/arg_repair.bend as ArgRepair
import ./base/reads.bend as RD

def ArgRepair.arg_repair_entry_reads(s, ok):
  RD.rd.top(s, FAr.get_req(s), RD.rd.req(s), ok)
