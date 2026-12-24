import Base
import ../../bend/shape.bend as S
import ../../bend/autolink_shapes.bend as AL
import ../../laws/autolink_shapes.bend as AutolinkShapes

def al.table(i: Nat) -> {AL.shape(i) == List.get(&2, S.Shape, AutolinkShapes.sp_table(), i) : Maybe<&2, S.Shape>}:
  match i:
    case 0n:
      {==}
    case 1n:
      {==}
    case 2n:
      {==}
    case 3n+k:
      {==}
