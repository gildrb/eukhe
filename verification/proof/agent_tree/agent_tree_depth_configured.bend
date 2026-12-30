import Base
import ../../bend/agent_tree.bend as T
import ../../laws/agent_tree.bend as AgentTree

def AgentTree.agent_tree_depth_configured(evs, d, n, m, s, lim, dl):
  AgentTree.agent_tree_depth_bound(evs, T.Bounds{d, n, m}, s, lim, dl)
