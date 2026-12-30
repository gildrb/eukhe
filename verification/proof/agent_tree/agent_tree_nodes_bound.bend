import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/reach.bend as AR

def AgentTree.agent_tree_nodes_bound(evs, b, s, lim, dl, e):
  AR.at_reach.nodes_bound(evs, b, s, lim, dl, e)
