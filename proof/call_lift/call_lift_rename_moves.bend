import Base
import ../../bend/call_lift.bend as Cl
import ../../laws/call_lift.bend as CallLift
import ./base/args.bend as LCallLiftArgs

def CallLift.call_lift_rename_moves(pre, x, post, from, to, rs, named, before, free):
  +nm = named
  %Equal.sym(Bool, Cl.has(List.append(&2, Cl.Arg, pre, x <> post), from), True{}, LCallLiftArgs.cll.has_at(pre, x, post, from, nm)) : {Cl.apply_op.rename(_, Cl.has(List.append(&2, Cl.Arg, pre, x <> post), to), from, to, List.append(&2, Cl.Arg, pre, x <> post), rs) == Cl.St{List.append(&2, Cl.Arg, pre, CallLift.renamed(x, to) <> post), List.append(&2, Cl.Receipt, rs, [Cl.Renamed{from, to}])} : Cl.St}
  %Equal.sym(Bool, Cl.has(List.append(&2, Cl.Arg, pre, x <> post), to), False{}, LCallLiftArgs.cll.has_is(List.append(&2, Cl.Arg, pre, x <> post), to, True{}, free)) : {Cl.apply_op.rename(True{}, _, from, to, List.append(&2, Cl.Arg, pre, x <> post), rs) == Cl.St{List.append(&2, Cl.Arg, pre, CallLift.renamed(x, to) <> post), List.append(&2, Cl.Receipt, rs, [Cl.Renamed{from, to}])} : Cl.St}
  %Equal.sym(List<&2, Cl.Arg>, Cl.rename(List.append(&2, Cl.Arg, pre, x <> post), from, to), List.append(&2, Cl.Arg, pre, CallLift.renamed(x, to) <> post), LCallLiftArgs.cll.rename_at(pre, x, post, from, to, nm, before)) : {Cl.St{_, List.append(&2, Cl.Receipt, rs, [Cl.Renamed{from, to}])} == Cl.St{List.append(&2, Cl.Arg, pre, CallLift.renamed(x, to) <> post), List.append(&2, Cl.Receipt, rs, [Cl.Renamed{from, to}])} : Cl.St}
  {==}
