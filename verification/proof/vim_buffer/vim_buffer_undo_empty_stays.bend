import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_undo_empty_stays(b, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match undo:
        case Nil{}:
          {==}
        case prev <> rest:
          B.vb.tcons_nil({V.undo_step(V.Buf{text, clip, prev <> rest, redo}) == V.Buf{text, clip, prev <> rest, redo} : V.Buffer}, prev, rest, h)
