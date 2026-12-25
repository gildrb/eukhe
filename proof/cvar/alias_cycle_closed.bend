import Base
import ../../bend/cvar.bend as Cv
import ../../laws/cvar/entry.bend as CvarEntry
import ./base/expand.bend as LE

def CvarEntry.alias_cycle_closed(as, ns, n, one, closed):
  +k = List.length(&2, Cv.Alias, as)
  +r = Cv.expand.go(k, Cv.body(as, n), as, Cv.Flat{Nil{}})
  %Equal.sym(Bool, CvarEntry.spec_cycle_in(Cv.fin(r), ns), CvarEntry.spec_cycle_in(r, ns), LE.ex.fin_in(r, ns)) : {_ == True{} : Bool}
  LE.ex.inv(k, as, ns, n, Nil{}, closed, one)
