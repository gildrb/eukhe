import Base
import ../../bend/selection.bend as M
import ../../laws/selection.bend as Selection

def Selection.sel_key_clears(s):
  match s:
    case M.St{m, last}:
      ({==}, ({==}, {==}))
