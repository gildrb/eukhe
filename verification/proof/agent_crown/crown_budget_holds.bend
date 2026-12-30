import Base
import ../../bend/agent_tree.bend as T
import ../../bend/agent_crown.bend as A
import ../../spec/agents/agent_tree.bend as S
import ../../spec/agents/agent_crown.bend as CS
import ../../laws/agent_tree.bend as AgentTree
import ../../laws/agent_crown.bend as AgentCrown
import ./base/budget.bend as B

def AgentCrown.crown_budget_holds(evs, b, s, m, dl):
  B.ac_bud.budget(evs, b, s, m, dl)
