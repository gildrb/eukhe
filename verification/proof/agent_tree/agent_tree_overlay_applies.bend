import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/patch.bend as LP

def AgentTree.agent_tree_overlay_applies(f, c, a, s):
  LP.at_patch.overlay_applies(f, c, a, s)
