import Base
import ../../laws/glob.bend as Glob
import ./base/utf8.bend as GU

def Glob.glob_utf8_layout(x, rest):
  GU.u8.b(x, rest, U32.is_lt(x, 128))
