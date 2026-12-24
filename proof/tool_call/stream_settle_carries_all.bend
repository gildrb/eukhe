import Base
import ../../laws/tool_call.bend as ToolCall
import ./base.bend as LA

def ToolCall.stream_settle_carries_all(first, es):
  %LA.tp.model(first, es) : {ToolCall.tc_kept(es, _) == ToolCall.tc_before_end(es, False{}) : List<&2, Bool>}
  LA.tp.k_open(es)
