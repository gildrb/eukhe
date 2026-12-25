import Base
import ../../bend/staging.bend as Sg
import ../../bend/listing.bend as Ls
import ../../laws/listing.bend as Listing
import ./base/order.bend as LO
import ./base/rows.bend as LR

def Listing.rows_newest_first(os):
  LR.lr.sorted_sort(Ls.rows.go(os, Ls.seens(os), 0n), LR.lr.dist_go(os, Ls.seens(os), 0n))
