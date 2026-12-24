import Base
import ../../bend/agent_tree.bend as T
import ../../bend/agent_crown.bend as A
import ../../spec/agents/agent_tree.bend as S
import ../../spec/agents/agent_crown.bend as CS
import ../../laws/agent_tree.bend as AgentTree
import ../../laws/agent_crown.bend as AgentCrown
import ./base/reach.bend as R

def AgentCrown.crown_no_orphan(evs, b, s, lim, dl):
  R.ac_reach.run_placed_all(evs, b, A.cinit(s, lim, dl), {==})
