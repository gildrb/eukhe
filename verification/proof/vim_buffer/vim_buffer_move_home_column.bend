import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_home_column(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, right, below}:
          {==}
