import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_X_undo_restores(b, l, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, 0n, right, below}:
          B.vb.zero_succ({VB.vb_lines_of(V.undo_step(V.delete_before(V.Buf{V.Txt{above, 0n, right, below}, clip, undo, redo}))) == VB.vb_lines_of(V.Buf{V.Txt{above, 0n, right, below}, clip, undo, redo}) : List<&2, Nat>}, l, h)
        case V.Txt{above, 1n+p, right, below}:
          {==}
