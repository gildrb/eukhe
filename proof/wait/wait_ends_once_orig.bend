# eukhe: the proof of LAW wait_ends_once_orig

import Base
import ../../bend/wait.bend as Wt
import ../../laws/wait.bend as WaitLaws
import ./base.bend as LA
import ./wait_ends_once.bend as History

def pw.bit(b: Bool) -> {WaitLaws.ww_bit(b) == Wt.once(b) : Nat}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def WaitLaws.wait_ends_once_orig(dl, xs):
  %pw.bit(Wt.exits(dl, xs)) : {List.length(&2, Wt.End, Wt.run(dl, xs)) == _ : Nat}
  %Equal.sym(Bool, Wt.exits(dl, xs), WaitLaws.ww_exits(dl, xs), LA.pw.exits(dl, xs)) : {List.length(&2, Wt.End, Wt.run(dl, xs)) == WaitLaws.ww_bit(_) : Nat}
  History.wait_ends_once(dl, xs)
