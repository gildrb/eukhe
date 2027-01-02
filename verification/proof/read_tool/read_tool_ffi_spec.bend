import Base
import ../../bend/ffi_read_tool.bend as FReadTool
import ../../bend/wire.bend as W
import ../../laws/read_tool.bend as ReadTool

def answer(b: Bool) -> {W.put_bool(b, "") == ReadTool.reply(b) : String}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def exact(r: W.Dec<String>) -> {FReadTool.run(r) == ReadTool.spec(r) : String}:
  match r:
    case W.Got{name, SNil{}}:
      answer(FReadTool.is_read(name))
    case W.Got{name, SCon{h, t}}:
      {==}
    case W.Bad{}:
      {==}

def ReadTool.read_tool_ffi_spec(input):
  exact(W.get_str(input))
