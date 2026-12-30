import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/edit.bend as E

def AgentTree.agent_tree_fail_quiets(b, t, p, q, n, e, r):
  %E.at_edit.edit_at(p, t, T.OpFail{q}, T.bound_depth(b)) : {AgentTree.failed_with(S.node_at(p, AgentTree.landed(_, t)), q) == True{} : Bool}
  E.at_edit.fail_q(p, t, q, n, T.bound_depth(b), e, r)
