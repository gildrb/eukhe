import Base
import ../../bend/tool_result.bend as Tr
import ../../spec/harness/tool_result.bend as S
import ../../laws/tool_result.bend as ToolResult

def ToolResult.tool_result_plan_error_image(pre, post):
  match pre:
    case Nil{}:
      {==}
    case i <> t:
      Equal.cong(List<&2, Tr.Out>, List<&2, Tr.Out>, z => Tr.plan.one(i, True{}) <> z, Tr.plan(True{}, List.append(&2, Bool, t, True{} <> post)), List.append(&2, Tr.Out, Tr.plan(True{}, t), Tr.Omit{S.line()} <> Tr.plan(True{}, post)), ToolResult.tool_result_plan_error_image(t, post))
