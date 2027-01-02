import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V
import ../../bend/wire.bend as W
import ../../bend/ffi_vim.bend as F
import ../base/logic/logic.bend as LLogic

def vmic.command(state: V.State, command: Nat, bad: {Bool.not(L.vim_command_tag_ok(command)) == True{} : Bool}) -> {F.decode(state, W.Got{command, SNil{}}) == "E vim: malformed request" : String}:
  match command:
    case 0n:
      LLogic.absurd({F.decode(state, W.Got{0n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 1n:
      LLogic.absurd({F.decode(state, W.Got{1n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 2n:
      LLogic.absurd({F.decode(state, W.Got{2n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 3n:
      LLogic.absurd({F.decode(state, W.Got{3n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 4n:
      LLogic.absurd({F.decode(state, W.Got{4n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 5n:
      LLogic.absurd({F.decode(state, W.Got{5n, SNil{}}) == "E vim: malformed request" : String}, bad)
    case 6n+p:
      {==}

def vmic.tail(state: V.State, command: Nat, tail: String, bad: {L.vim_command_tag_invalid_dec(W.Got{command, tail}) == True{} : Bool}) -> {F.decode(state, W.Got{command, tail}) == "E vim: malformed request" : String}:
  match tail:
    case SCon{_, _}:
      {==}
    case SNil{}:
      vmic.command(state, command, bad)

def vmic.decode(state: V.State, d: W.Dec<Nat>, bad: {L.vim_command_tag_invalid_dec(d) == True{} : Bool}) -> {F.decode(state, d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{command, tail}:
      vmic.tail(state, command, tail, bad)

def L.vim_wire_invalid_command_tag(state, rest, bad):
  match state:
    case V.NormalNone{}:
      vmic.decode(V.NormalNone{}, W.get_nat(rest), bad)
    case V.NormalDelete{}:
      vmic.decode(V.NormalDelete{}, W.get_nat(rest), bad)
    case V.NormalYank{}:
      vmic.decode(V.NormalYank{}, W.get_nat(rest), bad)
    case V.InsertNone{}:
      vmic.decode(V.InsertNone{}, W.get_nat(rest), bad)
