import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/tick.bend as LT

def AgentTree.agent_tree_tick_cancels_late_below(b, t, p, now, n, e, o):
  LT.at_tick.late_below(p, False{}, t, now, o)
