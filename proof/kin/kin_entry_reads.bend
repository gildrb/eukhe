import Base
import ../../bend/kin.bend as K
import ../../bend/ffi_kin.bend as FK
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/kin.bend as Kin
import ./base/entry.bend as LE
import ../base/wire_dec.bend as LD

def Kin.kin_entry_reads(s, ok):
  LE.kx.top(s, FK.get_req(s), LE.kx.go(s, Wr.get_nat(s), LD.dcw.nat(s)), ok)
