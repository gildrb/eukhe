import Base
import ../../bend/call_lift.bend as Cl
import ../../bend/ffi_call_lift.bend as FCl
import ../../bend/wire.bend as Wr
import ../../spec/harness/lift_wire.bend as SpW
import ../../laws/call_lift.bend as CallLift
import ./base/entry.bend as LCallLiftEntry

def CallLift.call_lift_entry_reads(cs, rest, fit):
  LCallLiftEntry.cle.req_rt(cs, rest, fit)
