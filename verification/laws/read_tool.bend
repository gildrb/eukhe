import Base
import ../bend/ffi_read_tool.bend as FReadTool
import ../bend/wire.bend as W
import ./runners.bend as Runners

def reply(read: Bool) -> String:
  match read:
    case True{}:
      "T"
    case False{}:
      "F"

def spec(request: W.Dec<String>) -> String:
  match request:
    case W.Got{name, SNil{}}:
      reply(Runners.named_in(name, Runners.read_names()))
    case _:
      "E read_tool: malformed request"

law read_tool_ffi_spec:
  for +input: String
  {FReadTool.ffi(input) == spec(W.get_str(input)) : String}
