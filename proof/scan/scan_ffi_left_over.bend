# eukhe: the proof of LAW scan_ffi_left_over

import Base
import ../../bend/scan.bend as Sc
import ../../bend/ffi_scan.bend as FSc
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../wire/wire_nat_exact.bend as PWireNatExact
import ../base/logic/logic.bend as LLogicLogic
import ../../laws/scan.bend as Scan
import ./base.bend as LAScan
def Scan.scan_ffi_left_over(q, h, t):
  %LAScan.sc_read(q, SCon{h, t}) : {FSc.ffi.got(_) == Wr.err("scan: input left after the request") : String}
  {==}
