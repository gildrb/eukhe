import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_right_column(b, r, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, 0n, below}:
          B.vb.zero_succ({VB.vb_cursor_col(V.motion(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo}, V.MoveRight{})) == 1n+VB.vb_cursor_col(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo}) : Nat}, r, h)
        case V.Txt{above, left, 1n+p, below}:
          {==}
