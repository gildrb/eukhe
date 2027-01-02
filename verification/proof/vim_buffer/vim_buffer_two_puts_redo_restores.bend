import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_two_puts_redo_restores(b, len, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text clip:
        case V.Txt{above, left, right, below} None{}:
          B.vb.none_some({VB.vb_lines_of(V.redo_step(V.redo_step(V.undo_step(V.undo_step(V.put_line(V.put_line(V.Buf{V.Txt{above, left, right, below}, None{}, undo, redo}))))))) == VB.vb_lines_of(V.put_line(V.put_line(V.Buf{V.Txt{above, left, right, below}, None{}, undo, redo}))) : List<&2, Nat>}, len, h)
        case V.Txt{above, left, right, below} Some{slen}:
          {==}
