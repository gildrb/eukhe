import Base
import ../../bend/shape.bend as S
import ../../laws/shape/match.bend as Shape
import ./base/sound.bend as LS
import ./base/complete.bend as LC

def Shape.shape_split_complete(ps, ws, s, r, h):
  LC.shc.complete(ws, ps, 0n, s, r, 1n+Shape.sp_left(s), LS.shs.lt_self(Shape.sp_left(s)), h)
