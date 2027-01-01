import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V

def L.vim_wire_missing_command_refused(state):
  match state:
    case V.NormalNone{}:
      {==}
    case V.NormalDelete{}:
      {==}
    case V.NormalYank{}:
      {==}
    case V.InsertNone{}:
      {==}
