import Base
import ../../bend/cache_marks.bend as Cm
import ../../bend/ffi_cache_marks.bend as FCm
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../../laws/cache_marks.bend as CacheMarks
import ./base.bend as LA

def CacheMarks.cache_marks_grant(placed, ws):
  +f = Nat.sub(4n, placed)
  Equal.trans(List<&2, Bool>, Cm.grant.go(ws, f), CacheMarks.sp_grant.go(ws, 0n, Nat.add(f, 0n)), CacheMarks.sp_grant.go(ws, 0n, f), LA.cmb.go(ws, f, 0n), Equal.cong(Nat, List<&2, Bool>, z => CacheMarks.sp_grant.go(ws, 0n, z), Nat.add(f, 0n), f, LA.cmb.add_zero(f)))
