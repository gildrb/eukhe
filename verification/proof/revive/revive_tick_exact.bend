import Base
import ../../bend/revive.bend as Rv
import ../../laws/revive.bend as Revive
import ./base.bend as LRv

def Revive.revive_tick_exact(h, r, at):
  %at : {Rv.tick(h, _) == Nat.mod(1n+r, h) : Nat}
  Equal.sym(Nat, Nat.mod(1n+r, h), Rv.tick(h, Nat.mod(r, h)), LRv.rvb.mod_step(r, h))
