import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_yank_line_keeps_history(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      {==}
