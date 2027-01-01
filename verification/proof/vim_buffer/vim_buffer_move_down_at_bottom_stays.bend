import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_down_at_bottom_stays(b, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, right, Nil{}}:
          {==}
        case V.Txt{above, left, right, next <> tail}:
          B.vb.cons_nil({V.motion(V.Buf{V.Txt{above, left, right, next <> tail}, clip, undo, redo}, V.MoveDown{}) == V.Buf{V.Txt{above, left, right, next <> tail}, clip, undo, redo} : V.Buffer}, next, tail, h)
