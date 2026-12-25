import Base
import ../../../bend/dash.bend as Da
import ../../../laws/dash.bend as Dash

def sw.in(+x: U32, xs: List<&2, U32>) -> {Da.space.in(x, xs) == Dash.sp_in(x, xs) : Bool}:
  match xs:
    case Nil{}:
      {==}
    case +y <> rest:
      Equal.cong(Bool, Bool, z => Bool.or(U32.is_eq(x, y), z), Da.space.in(x, rest), Dash.sp_in(x, rest), sw.in(x, rest))

def sw.space(c: Char) -> {Da.space(c) == Dash.sp_space(c) : Bool}:
  sw.in(Char.to_u32(c), Da.spaces())
