import Base
import ../../bend/agent_tree.bend as T
import ../../laws/agent_tree.bend as AgentTree

def AgentTree.agent_tree_info_reads(i, own, l, r):
  match i:
    case T.Info{st, s, lim, sp, dl, p}:
      {==}
