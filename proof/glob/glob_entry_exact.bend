import Base
import ../../bend/ffi_glob.bend as FG
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/glob/entry.bend as Glob
import ./base/entry.bend as GE

def Glob.glob_entry_exact(s, ok):
  GE.ge.x.top(s, FG.get_req(s), GE.ge.x.tag(s, Wr.get_nat(s), {==}), ok)
