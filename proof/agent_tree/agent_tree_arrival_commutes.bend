import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/patch.bend as LP

def AgentTree.agent_tree_arrival_commutes(f, c, a, sa, x, sb, e):
  LP.at_patch.arrival(f, c, a, sa, x, sb, e)
