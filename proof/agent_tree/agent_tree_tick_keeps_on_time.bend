import Base
import ../../bend/agent_tree.bend as T
import ../../spec/agents/agent_tree.bend as S
import ../../laws/agent_tree.bend as AgentTree
import ./base/edit.bend as E

def AgentTree.agent_tree_tick_keeps_on_time(b, t, now, e):
  %E.at_edit.tick_keep(t, now, e) : {T.Took{T.tick(t, now, False{})} == T.Took{_} : T.Step}
  {==}
