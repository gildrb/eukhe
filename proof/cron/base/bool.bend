import Base
import ../../base/logic/logic.bend as Logic
import ./logic.bend as LALogic

def pc.no_clear(b: Bool, +hd: Bool, live: {hd == False{} : Bool}) -> {Bool.or(Bool.and(b, Bool.not(Bool.or(b, False{}))), hd) == False{} : Bool}:
  match b:
    case True{}:
      live
    case False{}:
      live

def pc.or_ff(a: Bool, +b: Bool, ha: {a == False{} : Bool}, hb: {b == False{} : Bool}) -> {Bool.or(a, b) == False{} : Bool}:
  match a:
    case True{}:
      Logic.absurd_true({Bool.or(True{}, b) == False{} : Bool}, ha)
    case False{}:
      hb
