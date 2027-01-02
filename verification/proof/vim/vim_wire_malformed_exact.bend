import Base
import ../../laws/vim.bend as L
import ../../bend/vim.bend as V
import ../../bend/wire.bend as W
import ../../bend/ffi_vim.bend as F
import ../base/logic/logic.bend as LLogic

def vme.and_false_l(a: Bool, b: Bool, ha: {a == True{} : Bool}, h: {Bool.and(a, b) == False{} : Bool}) -> {b == False{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      LLogic.absurd({b == False{} : Bool}, ha)

def vme.contra(-A: Type, tag: Nat, command: Nat, tag_ok: {L.vim_state_tag_ok(tag) == True{} : Bool}, cmd_ok: {L.vim_command_tag_ok(command) == True{} : Bool}, no: {Bool.and(L.vim_state_tag_ok(tag), L.vim_command_tag_ok(command)) == False{} : Bool}) -> A:
  +hcmd = vme.and_false_l(L.vim_state_tag_ok(tag), L.vim_command_tag_ok(command), tag_ok, no)
  LLogic.absurd(A, Equal.trans(Bool, False{}, L.vim_command_tag_ok(command), True{}, Equal.sym(Bool, L.vim_command_tag_ok(command), False{}, hcmd), cmd_ok))

def vme.command(tag: Nat, command: Nat, state: V.State, tag_ok: {L.vim_state_tag_ok(tag) == True{} : Bool}, no: {Bool.and(L.vim_state_tag_ok(tag), L.vim_command_tag_ok(command)) == False{} : Bool}) -> {F.command_field(state, V.command_of(command)) == "E vim: malformed request" : String}:
  match command:
    case 0n:
      vme.contra({F.command_field(state, V.command_of(0n)) == "E vim: malformed request" : String}, tag, 0n, tag_ok, {==}, no)
    case 1n:
      vme.contra({F.command_field(state, V.command_of(1n)) == "E vim: malformed request" : String}, tag, 1n, tag_ok, {==}, no)
    case 2n:
      vme.contra({F.command_field(state, V.command_of(2n)) == "E vim: malformed request" : String}, tag, 2n, tag_ok, {==}, no)
    case 3n:
      vme.contra({F.command_field(state, V.command_of(3n)) == "E vim: malformed request" : String}, tag, 3n, tag_ok, {==}, no)
    case 4n:
      vme.contra({F.command_field(state, V.command_of(4n)) == "E vim: malformed request" : String}, tag, 4n, tag_ok, {==}, no)
    case 5n:
      vme.contra({F.command_field(state, V.command_of(5n)) == "E vim: malformed request" : String}, tag, 5n, tag_ok, {==}, no)
    case 6n+p:
      {==}

def vme.tail(tag: Nat, command: Nat, state: V.State, tail: String, tag_ok: {L.vim_state_tag_ok(tag) == True{} : Bool}, no: {L.vim_tail_ok(tag, command, tail) == False{} : Bool}) -> {F.decode(state, W.Got{command, tail}) == "E vim: malformed request" : String}:
  match tail:
    case SCon{_, _}:
      {==}
    case SNil{}:
      vme.command(tag, command, state, tag_ok, no)

def vme.decode(tag: Nat, state: V.State, d: W.Dec<Nat>, tag_ok: {L.vim_state_tag_ok(tag) == True{} : Bool}, no: {L.vim_after_state(tag, d) == False{} : Bool}) -> {F.decode(state, d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{command, tail}:
      vme.tail(tag, command, state, tail, tag_ok, no)

def vme.state(tag: Nat, rest: String, no: {L.vim_after_state(tag, W.get_nat(rest)) == False{} : Bool}) -> {F.state_field(V.state_of(tag), W.get_nat(rest)) == "E vim: malformed request" : String}:
  match tag:
    case 0n:
      vme.decode(0n, V.NormalNone{}, W.get_nat(rest), {==}, no)
    case 1n:
      vme.decode(1n, V.NormalDelete{}, W.get_nat(rest), {==}, no)
    case 2n:
      vme.decode(2n, V.NormalYank{}, W.get_nat(rest), {==}, no)
    case 3n:
      vme.decode(3n, V.InsertNone{}, W.get_nat(rest), {==}, no)
    case 4n+p:
      {==}

def vme.first(d: W.Dec<Nat>, no: {L.vim_accepts_dec(d) == False{} : Bool}) -> {F.first(d) == "E vim: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{tag, rest}:
      vme.state(tag, rest, no)

def L.vim_wire_malformed_exact(s, no):
  vme.first(W.get_nat(s), no)
