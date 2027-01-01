import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_redo_empty_stays(b, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match redo:
        case Nil{}:
          {==}
        case next <> rest:
          B.vb.tcons_nil({V.redo_step(V.Buf{text, clip, undo, next <> rest}) == V.Buf{text, clip, undo, next <> rest} : V.Buffer}, next, rest, h)
