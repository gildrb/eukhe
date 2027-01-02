import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_motion_keeps_frame(b, m):
  match b m:
    case V.Buf{text, clip, undo, redo} V.MoveLeft{}:
      {==}
    case V.Buf{text, clip, undo, redo} V.MoveRight{}:
      {==}
    case V.Buf{text, clip, undo, redo} V.MoveUp{}:
      {==}
    case V.Buf{text, clip, undo, redo} V.MoveDown{}:
      {==}
    case V.Buf{text, clip, undo, redo} V.MoveLineStart{}:
      {==}
    case V.Buf{text, clip, undo, redo} V.MoveLineEnd{}:
      {==}
