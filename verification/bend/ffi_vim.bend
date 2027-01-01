import Base
import ./wire.bend as W
import ./vim.bend as V

def malformed() -> String:
  W.err("vim: malformed request")

def rendered(state: V.State) -> String:
  W.put_nat(V.state_tag(state), "")

def command_field(state: V.State, m: Maybe<&2, V.Command>) -> String:
  match m:
    case Some{c}:
      rendered(V.step(state, c))
    case None{}:
      malformed()

def decode(state: V.State, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{command, SNil{}}:
      command_field(state, V.command_of(command))
    case _:
      malformed()

def state_field(m: Maybe<&2, V.State>, d: W.Dec<Nat>) -> String:
  match m:
    case Some{state}:
      decode(state, d)
    case None{}:
      malformed()

def first(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{state, rest}:
      state_field(V.state_of(state), W.get_nat(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  first(W.get_nat(input))
