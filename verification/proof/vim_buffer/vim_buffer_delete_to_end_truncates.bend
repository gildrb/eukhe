import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_delete_to_end_truncates(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, 0n, below}:
          %B.vb.add_zero(left) : {Nat.add(left, 0n) == _ : Nat}
          {==}
        case V.Txt{above, left, 1n+p, below}:
          %B.vb.add_zero(left) : {Nat.add(left, 0n) == _ : Nat}
          {==}
