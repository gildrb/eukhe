import Base
import ../../bend/shape.bend as S
import ../../bend/image_marker_shapes.bend as IM
import ../../laws/image_marker_shapes.bend as ImageMarkerShapes

def im.table(i: Nat) -> {IM.shape(i) == List.get(&2, S.Shape, [ImageMarkerShapes.sp_marker()], i) : Maybe<&2, S.Shape>}:
  match i:
    case 0n:
      {==}
    case 1n+k:
      {==}
