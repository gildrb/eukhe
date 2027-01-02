import Base
import ../../laws/vim.bend as L
import ../../bend/wire.bend as W
import ../../bend/ffi_vim.bend as F
import ../base/logic/logic.bend as LLogic

def vmbn.got(d: W.Dec<Nat>, bad: {L.vim_bad_numeral_dec(d) == True{} : Bool}) -> {F.first(d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{tag, rest}:
      LLogic.absurd({F.first(W.Got{tag, rest}) == "E vim: malformed request" : String}, bad)

def L.vim_wire_bad_state_numeral(s, bad):
  vmbn.got(W.get_nat(s), bad)
