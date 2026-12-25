import Base
import ../../bend/cvar.bend as Cv
import ../../bend/ffi_cvar.bend as FCv
import ../../bend/wire.bend as Wr
import ../../laws/cvar/entry.bend as Cvar
import ../../laws/cvar_entry.bend as CvarEntry
import ./base.bend as LB

def CvarEntry.cvar_step_exact(bs, as, s):
  LB.cve.key(bs, as, Wr.get_nat(s))
