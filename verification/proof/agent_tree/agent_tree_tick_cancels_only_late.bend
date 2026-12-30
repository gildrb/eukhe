import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/tick.bend as LT

def AgentTree.agent_tree_tick_cancels_only_late(b, t, p, now, n, e, r, o):
  LT.at_tick.keeps(p, t, now, n, e, r, o)
