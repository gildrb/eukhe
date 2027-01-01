import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_redo_undo_round_trip(b, next, rest, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match redo:
        case Nil{}:
          B.vb.tnil_cons({V.undo_step(V.redo_step(V.Buf{text, clip, undo, Nil{}})) == V.Buf{text, clip, undo, Nil{}} : V.Buffer}, next, rest, h)
        case next2 <> rest2:
          {==}
