import Base
import ../../bend/call_lift.bend as Cl
import ../../laws/call_lift.bend as CallLift
import ./base/args.bend as LCallLiftArgs

def CallLift.call_lift_fill_present(args, key, json, rs, present):
  %Equal.sym(Bool, Cl.has(args, key), True{}, LCallLiftArgs.cll.has_is(args, key, False{}, present)) : {Cl.apply_op.fill(_, key, json, args, rs) == Cl.St{args, rs} : Cl.St}
  {==}
