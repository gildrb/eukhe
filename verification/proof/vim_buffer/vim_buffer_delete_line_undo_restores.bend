import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_delete_line_undo_restores(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, right, below}:
          match above:
            case Nil{}:
              match below:
                case Nil{}:
                  {==}
                case h <> tail:
                  {==}
            case h <> tail:
              match below:
                case Nil{}:
                  {==}
                case hb <> tb:
                  {==}
