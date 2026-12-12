# eukhe: the proof of LAW wait_arrival_wins_orig

import Base
import ../../bend/wait.bend as Wt
import ../../laws/wait.bend as WaitLaws
import ./base.bend as LA
import ./wait_arrival_wins.bend as History

def WaitLaws.wait_arrival_wins_orig(dl, pre, post, calm):
  +eq = LA.pw.exits(dl, pre)
  +history = Equal.sym(Bool, Wt.exits(dl, pre), WaitLaws.ww_exits(dl, pre), eq)
  +h = Equal.trans(Bool, WaitLaws.ww_exits(dl, pre), Wt.exits(dl, pre), False{}, history, calm)
  History.wait_arrival_wins(dl, pre, post, h)
