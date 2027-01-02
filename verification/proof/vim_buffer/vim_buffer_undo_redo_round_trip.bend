import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_undo_redo_round_trip(b, prev, rest, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match undo:
        case Nil{}:
          B.vb.tnil_cons({V.redo_step(V.undo_step(V.Buf{text, clip, Nil{}, redo})) == V.Buf{text, clip, Nil{}, redo} : V.Buffer}, prev, rest, h)
        case prev2 <> rest2:
          {==}
