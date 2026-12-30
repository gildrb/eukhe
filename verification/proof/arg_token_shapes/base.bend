import Base
import ../../bend/shape.bend as S
import ../../bend/arg_token_shapes.bend as AT
import ../../laws/arg_token_shapes.bend as ArgTokenShapes

def at.table(i: Nat) -> {AT.shape(i) == List.get(&2, S.Shape, ArgTokenShapes.sp_table(), i) : Maybe<&2, S.Shape>}:
  match i:
    case 0n:
      {==}
    case 1n:
      {==}
    case 2n+k:
      {==}
