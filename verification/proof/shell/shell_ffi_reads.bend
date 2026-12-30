import Base
import ../../laws/shell.bend as Shell
import ./base.bend as LASh

def Shell.shell_ffi_reads(q, rest, fits):
  LASh.sh.rt(q, rest, fits)
