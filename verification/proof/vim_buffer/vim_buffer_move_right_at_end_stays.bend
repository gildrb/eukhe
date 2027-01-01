import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_right_at_end_stays(b, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, 0n, below}:
          {==}
        case V.Txt{above, left, 1n+p, below}:
          B.vb.succ_zero({V.motion(V.Buf{V.Txt{above, left, 1n+p, below}, clip, undo, redo}, V.MoveRight{}) == V.Buf{V.Txt{above, left, 1n+p, below}, clip, undo, redo} : V.Buffer}, p, h)
