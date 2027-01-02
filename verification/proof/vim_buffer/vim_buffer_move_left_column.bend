import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_left_column(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, 0n, right, below}:
          {==}
        case V.Txt{above, 1n+p, right, below}:
          %B.vb.sub_zero(p) : {_ == Nat.sub(p, 0n) : Nat}
          {==}
