import Base
import ../../bend/ffi_semver.bend as FSv
import ../../bend/semver.bend as Sv
import ../../bend/wire.bend as Wr
import ../../laws/semver.bend as Semver
import ./base.bend as LASemver

def Semver.semver_ffi_exact(s, ok):
  LASemver.sv_ex_top(s, Wr.get_nat(s), {==}, ok)
