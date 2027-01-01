import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_X_deletes_one(b, l, h):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, 0n, right, below}:
          B.vb.zero_succ({VB.vb_line_len(V.delete_before(V.Buf{V.Txt{above, 0n, right, below}, clip, undo, redo})) == Nat.sub(VB.vb_line_len(V.Buf{V.Txt{above, 0n, right, below}, clip, undo, redo}), 1n) : Nat}, l, h)
        case V.Txt{above, 1n+p, right, below}:
          B.vb.drop_succ_l(p, right)
