import Base
import ../../bend/color.bend as Co
import ../../bend/tui_color.bend as TC
import ../../laws/tui_color.bend as TuiColor

def pb.has(xs: List<&2, Co.Rgb>, r: Nat) -> {Maybe.is_some(&2, Co.Rgb, List.get(&2, Co.Rgb, xs, r)) == Nat.is_lt(r, List.length(&2, Co.Rgb, xs)) : Bool}:
  match xs r:
    case Nil{} 0n:
      {==}
    case Nil{} 1n+j:
      {==}
    case Con{x, t} 0n:
      {==}
    case Con{x, t} 1n+j:
      pb.has(t, j)

def TuiColor.tui_paints_bound(xs, rs):
  match rs:
    case Nil{}:
      {==}
    case Con{+r, rest}:
      %TuiColor.tui_paints_bound(xs, rest) : {Bool.and(Maybe.is_some(&2, Co.Rgb, List.get(&2, Co.Rgb, xs, r)), TC.paints(xs, rest)) == Bool.and(Nat.is_lt(r, List.length(&2, Co.Rgb, xs)), _) : Bool}
      %pb.has(xs, r) : {Bool.and(Maybe.is_some(&2, Co.Rgb, List.get(&2, Co.Rgb, xs, r)), TC.paints(xs, rest)) == Bool.and(_, TC.paints(xs, rest)) : Bool}
      {==}
