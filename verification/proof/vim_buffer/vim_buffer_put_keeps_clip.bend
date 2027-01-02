import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_put_keeps_clip(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text clip:
        case V.Txt{above, left, right, below} None{}:
          {==}
        case V.Txt{above, left, right, below} Some{len}:
          {==}
