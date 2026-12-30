import Base
import ../../bend/agent_tree.bend as T
import ../../bend/agent_crown.bend as A
import ../../spec/agents/agent_tree.bend as S
import ../../spec/agents/agent_crown.bend as CS
import ../../laws/agent_tree.bend as AgentTree
import ../../laws/agent_crown.bend as AgentCrown
import ./base/reach.bend as R

def ac_nb.bound(+evs: List<&2, A.CEv>, +b: T.Bounds, +s: List<&2, Bool>, +lim: T.Lim, +dl: T.Lim, e: {Nat.is_le(1n, T.bound_nodes(b)) == True{} : Bool}) -> {Nat.is_le(CS.crown_nodes(A.crun(evs, b, A.cinit(s, lim, dl))), T.bound_nodes(b)) == True{} : Bool}:
  %Equal.sym(Bool, Nat.is_le(CS.crown_nodes(A.crun(evs, b, A.cinit(s, lim, dl))), T.bound_nodes(b)), R.ac_reach.nb(A.crun(evs, b, A.cinit(s, lim, dl)), T.bound_nodes(b)), R.ac_reach.nodes_eq(A.crun(evs, b, A.cinit(s, lim, dl)), T.bound_nodes(b))) : {_ == True{} : Bool}
  R.ac_reach.run_nb_all(evs, b, A.cinit(s, lim, dl), e)

def AgentCrown.crown_nodes_bound(evs, b, s, lim, dl, e):
  ac_nb.bound(evs, b, s, lim, dl, e)
