import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V

def L.vim_start_delete_only_normal(state):
  match state:
    case V.NormalNone{}:
      {==}
    case V.InsertNone{}:
      {==}
    case V.NormalDelete{}:
      {==}
    case V.NormalYank{}:
      {==}
