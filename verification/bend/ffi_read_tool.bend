import Base
import ./runners.bend as Ru
import ./wire.bend as W

def contains(ts: List<&2, Ru.ToolReg>, +name: String) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case tool <> rest:
      String.eq(Ru.ToolReg.name(tool), name) || contains(rest, name)

def is_read(name: String) -> Bool:
  contains(List.append(&2, Ru.ToolReg, Ru.read.tools(), Ru.chat.tools(True{})), name)

def malformed() -> String:
  W.err("read_tool: malformed request")

def run(request: W.Dec<String>) -> String:
  match request:
    case W.Got{name, SNil{}}:
      W.put_bool(is_read(name), "")
    case W.Got{name, SCon{h, t}}:
      malformed()
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  run(W.get_str(input))
