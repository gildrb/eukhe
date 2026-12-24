import Base
import ../../bend/ffi_glob.bend as FG
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/glob.bend as Glob
import ./base/match.bend as GB

def Glob.glob_full(bs, its):
  GB.gb.full(bs, its)
