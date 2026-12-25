import Base
import ../../bend/wire_flat.bend as Fl
import ../../laws/shell.bend as Shell
import ../base/wire.bend as LWire

def Shell.shell_unflat_reads(xss):
  LWire.fe.unflat_flat(xss)
