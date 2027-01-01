import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_x_deletes_one(b, r, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, 0n, below}:
          B.vb.zero_succ({VB.vb_line_len(V.delete_char(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo})) == Nat.sub(VB.vb_line_len(V.Buf{V.Txt{above, left, 0n, below}, clip, undo, redo}), 1n) : Nat}, r, h)
        case V.Txt{above, left, 1n+p, below}:
          B.vb.drop_succ_r(left, p)
