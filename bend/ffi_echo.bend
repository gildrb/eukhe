import Base
import ./wire.bend as W

def ffi(input: String) -> String:
  input

type St is Type:
  Echo{n: Nat, last: String}
  Refused{}

def open.start(n: Maybe<&2, U32>) -> St & String:
  match n:
    case Some{+k}:
      (Echo{U32.to_nat(k), ""}, U32.show(k))
    case None{}:
      (Refused{}, W.err("echo: open wants a decimal U32"))

def open(input: String) -> St & String:
  open.start(U32.read(input))

def step(s: St, input: String) -> St & String:
  match s:
    case Echo{+n, last}:
      (Echo{(n + 1n : Nat), input}, Nat.show((n + 1n : Nat)) ++ " " ++ last)
    case Refused{}:
      (Refused{}, W.err("echo: the open was refused"))
