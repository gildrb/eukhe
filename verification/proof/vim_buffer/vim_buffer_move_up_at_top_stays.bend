import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_move_up_at_top_stays(b, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{Nil{}, left, right, below}:
          {==}
        case V.Txt{prev <> tail, left, right, below}:
          B.vb.cons_nil({V.motion(V.Buf{V.Txt{prev <> tail, left, right, below}, clip, undo, redo}, V.MoveUp{}) == V.Buf{V.Txt{prev <> tail, left, right, below}, clip, undo, redo} : V.Buffer}, prev, tail, h)
