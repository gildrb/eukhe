import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/reach.bend as AR

def AgentTree.agent_tree_budget_holds(evs, b, s, lim, dl):
  AR.at_reach.budget_holds(evs, b, s, lim, dl)
