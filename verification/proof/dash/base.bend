import Base
import ../base/logic/logic.bend as Logic
import ../../bend/dash.bend as Da
import ../../laws/dash.bend as Dash

def pe.and_l(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      h

def pe.and_r(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      Logic.absurd({b == True{} : Bool}, h)

def pe.and_tt(-a: Bool, -b: Bool, ea: {a == True{} : Bool}, eb: {b == True{} : Bool}) -> {Bool.and(a, b) == True{} : Bool}:
  %Equal.sym(Bool, a, True{}, ea) : {Bool.and(_, b) == True{} : Bool}
  eb

def pa.check_some(m: Maybe<&2, List<&2, Nat>>, +b: Bool, e: {Dash.sp_has(m) == True{} : Bool}) -> {Da.check(m, b) == Da.pass.matches(b) : Da.Pass}:
  match m:
    case None{}:
      Logic.absurd({Da.check(None{}, b) == Da.pass.matches(b) : Da.Pass}, e)
    case Some{bs}:
      {==}

def pa.check_none(m: Maybe<&2, List<&2, Nat>>, +b: Bool, e: {Dash.sp_has(m) == False{} : Bool}) -> {Da.check(m, b) == Da.Refuse{Da.unset()} : Da.Pass}:
  match m:
    case None{}:
      {==}
    case Some{bs}:
      Logic.absurd_true({Da.check(Some{bs}, b) == Da.Refuse{Da.unset()} : Da.Pass}, e)

def pa.held_some(m: Maybe<&2, List<&2, Nat>>, +mode: Nat, e: {Dash.sp_has(m) == True{} : Bool}) -> {Da.keep.held(m, mode) == Da.keep.mode(mode) : Da.Keep}:
  match m:
    case None{}:
      Logic.absurd({Da.keep.held(None{}, mode) == Da.keep.mode(mode) : Da.Keep}, e)
    case Some{bs}:
      {==}

def pa.held_none(m: Maybe<&2, List<&2, Nat>>, +mode: Nat, e: {Dash.sp_has(m) == False{} : Bool}) -> {Da.keep.held(m, mode) == Da.Tokenless{} : Da.Keep}:
  match m:
    case None{}:
      {==}
    case Some{bs}:
      Logic.absurd_true({Da.keep.held(Some{bs}, mode) == Da.Tokenless{} : Da.Keep}, e)
