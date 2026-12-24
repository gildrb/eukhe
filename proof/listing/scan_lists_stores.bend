import Base
import ../../bend/staging.bend as Sg
import ../../bend/listing.bend as Ls
import ../../laws/listing.bend as Listing
import ./base/scan.bend as LA
import ./base/verdict.bend as LV

def Listing.scan_lists_stores(es, n):
  %Equal.sym(List<&2, Ls.Pick>, Ls.scan.go(es, es), LA.ls.sp_scan.go(es, es), LA.ls.scan_go(es, es)) : {Listing.sp_has_store(n, _) == Listing.sp_store_named(n, es) : Bool}
  LV.lsv.stores(n, es, es)
