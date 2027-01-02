import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V
import ../../bend/ffi_vim.bend as F

def L.vim_wire_valid(state, command):
  match state command:
    case V.NormalNone{} V.Escape{}:
      {==}
    case V.NormalNone{} V.InsertCommand{}:
      {==}
    case V.NormalNone{} V.StartDelete{}:
      {==}
    case V.NormalNone{} V.StartYank{}:
      {==}
    case V.NormalNone{} V.Motion{}:
      {==}
    case V.NormalNone{} V.Other{}:
      {==}
    case V.NormalDelete{} V.Escape{}:
      {==}
    case V.NormalDelete{} V.InsertCommand{}:
      {==}
    case V.NormalDelete{} V.StartDelete{}:
      {==}
    case V.NormalDelete{} V.StartYank{}:
      {==}
    case V.NormalDelete{} V.Motion{}:
      {==}
    case V.NormalDelete{} V.Other{}:
      {==}
    case V.NormalYank{} V.Escape{}:
      {==}
    case V.NormalYank{} V.InsertCommand{}:
      {==}
    case V.NormalYank{} V.StartDelete{}:
      {==}
    case V.NormalYank{} V.StartYank{}:
      {==}
    case V.NormalYank{} V.Motion{}:
      {==}
    case V.NormalYank{} V.Other{}:
      {==}
    case V.InsertNone{} V.Escape{}:
      {==}
    case V.InsertNone{} V.InsertCommand{}:
      {==}
    case V.InsertNone{} V.StartDelete{}:
      {==}
    case V.InsertNone{} V.StartYank{}:
      {==}
    case V.InsertNone{} V.Motion{}:
      {==}
    case V.InsertNone{} V.Other{}:
      {==}
