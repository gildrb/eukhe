import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V
import ../../bend/wire.bend as W
import ../../bend/ffi_vim.bend as F
import ../base/logic/logic.bend as LLogic

def vmbc.decode(state: V.State, d: W.Dec<Nat>, bad: {L.vim_bad_numeral_dec(d) == True{} : Bool}) -> {F.decode(state, d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{command, tail}:
      LLogic.absurd({F.decode(state, W.Got{command, tail}) == "E vim: malformed request" : String}, bad)

def L.vim_wire_bad_command_numeral(state, rest, bad):
  match state:
    case V.NormalNone{}:
      vmbc.decode(V.NormalNone{}, W.get_nat(rest), bad)
    case V.NormalDelete{}:
      vmbc.decode(V.NormalDelete{}, W.get_nat(rest), bad)
    case V.NormalYank{}:
      vmbc.decode(V.NormalYank{}, W.get_nat(rest), bad)
    case V.InsertNone{}:
      vmbc.decode(V.InsertNone{}, W.get_nat(rest), bad)
