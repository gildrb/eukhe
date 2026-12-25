import Base
import ./shape.bend as S

def marker() -> S.Shape:
  S.Shape{S.Anywhere{}, [S.Lit{"[image #"}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{"]"}], False{}}

def shape(i: Nat) -> Maybe<&2, S.Shape>:
  match i:
    case 0n:
      Some{marker()}
    case 1n+k:
      None{}
