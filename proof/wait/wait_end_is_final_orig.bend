# eukhe: the proof of LAW wait_end_is_final_orig

import Base
import ../../bend/wait.bend as Wt
import ../../laws/wait.bend as WaitLaws
import ./base.bend as LA
import ./wait_end_is_final.bend as History

def WaitLaws.wait_end_is_final_orig(dl, pre, post, stop):
  +eq = LA.pw.stops(dl, pre)
  +history = Equal.sym(Bool, Wt.stops(dl, pre), WaitLaws.ww_stops(dl, pre), eq)
  +h = Equal.trans(Bool, WaitLaws.ww_stops(dl, pre), Wt.stops(dl, pre), True{}, history, stop)
  History.wait_end_is_final(dl, pre, post, h)
