import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_delete_to_end_undo_restores(b, r, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, 0n, below}:
          B.vb.zero_succ({VB.vb_lines_of(V.undo_step(V.delete_to_end(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo}))) == VB.vb_lines_of(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo}) : List<&2, Nat>}, r, h)
        case V.Txt{above, left, 1n+p, below}:
          {==}
