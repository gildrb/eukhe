import Base
import ../../bend/revive.bend as Rv
import ../../laws/revive.bend as Revive
import ./base.bend as LRv

def Revive.revive_since_exact(h, r, c, at):
  %at : {Rv.since(c, h, _) == Nat.mod(Nat.add(r, c), h) : Nat}
  LRv.rvb.since_mod(c, h, r)
