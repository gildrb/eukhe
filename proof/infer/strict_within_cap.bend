# eukhe: the proof of LAW strict_within_cap

import Base
import ../../bend/infer.bend as If
import ../../laws/infer.bend as Infer
import ../base/nat.bend as LNat

# The strict schema budget
# ------------------------

def pi.take_len(xs: List<&2, If.ToolPrio>, n: Nat) -> {Nat.is_le(List.length(&2, If.ToolPrio, List.take(&2, If.ToolPrio, xs, n)), n) == True{} : Bool}:
  match xs n:
    case Nil{} _:
      LNat.zero_le(n)
    case h <> t 0n:
      {==}
    case h <> t 1n+p:
      pi.take_len(t, p)

def pi.strict_within_cap(+cap: Nat, +ts: List<&2, If.ToolPrio>) -> {Nat.is_le(List.length(&2, If.ToolPrio, Pair.fst(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict(cap, ts))), cap) == True{} : Bool}:
  pi.take_len(If.rank(ts), cap)

def Infer.strict_within_cap(cap, ts):
  pi.strict_within_cap(cap, ts)
