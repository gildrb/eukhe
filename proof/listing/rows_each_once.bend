import Base
import ../../bend/staging.bend as Sg
import ../../bend/listing.bend as Ls
import ../../laws/listing.bend as Listing
import ./base/order.bend as LO
import ./base/rows.bend as LR

def Listing.rows_each_once(os, i):
  %LR.lr.seens(os) : {Listing.sp_count(i, Listing.sp_ats(Ls.rows(os))) == Listing.sp_count_listed(os, _, 0n, i) : Nat}
  Equal.trans(Nat, Listing.sp_count(i, Listing.sp_ats(Ls.sort(Ls.rows.go(os, Ls.seens(os), 0n)))), Listing.sp_count(i, Listing.sp_ats(Ls.rows.go(os, Ls.seens(os), 0n))), Listing.sp_count_listed(os, Ls.seens(os), 0n, i),
    LR.lr.count_sort(Ls.rows.go(os, Ls.seens(os), 0n), i), LR.lr.count_go(os, Ls.seens(os), 0n, i))
