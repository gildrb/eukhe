import Base
import ../../laws/vim.bend as L
import ../../bend/wire.bend as W
import ../../bend/ffi_vim.bend as F
import ../base/logic/logic.bend as LLogic

def vmis.tag(tag: Nat, rest: String, bad: {L.vim_state_tag_invalid_dec(W.Got{tag, rest}) == True{} : Bool}) -> {F.first(W.Got{tag, rest}) == "E vim: malformed request" : String}:
  match tag:
    case 0n:
      LLogic.absurd({F.first(W.Got{0n, rest}) == "E vim: malformed request" : String}, bad)
    case 1n:
      LLogic.absurd({F.first(W.Got{1n, rest}) == "E vim: malformed request" : String}, bad)
    case 2n:
      LLogic.absurd({F.first(W.Got{2n, rest}) == "E vim: malformed request" : String}, bad)
    case 3n:
      LLogic.absurd({F.first(W.Got{3n, rest}) == "E vim: malformed request" : String}, bad)
    case 4n+p:
      {==}

def vmis.first(d: W.Dec<Nat>, bad: {L.vim_state_tag_invalid_dec(d) == True{} : Bool}) -> {F.first(d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{tag, rest}:
      vmis.tag(tag, rest, bad)

def L.vim_wire_invalid_state_tag(s, bad):
  vmis.first(W.get_nat(s), bad)
