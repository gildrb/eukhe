import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/edit.bend as E

def AgentTree.agent_tree_spend_is_spec(b, t, p, a):
  %E.at_edit.edit_at(p, t, T.OpSpend{a}, T.bound_depth(b)) : {_ == AgentTree.spend_spec(t, p, a) : T.Step}
  E.at_edit.spend_m(S.node_at(p, t), t, p, a, T.bound_depth(b))
