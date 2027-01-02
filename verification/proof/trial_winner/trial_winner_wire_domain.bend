import Base
import ../../laws/trial_winner.bend as L
import ../../bend/wire.bend as W
import ../../bend/ffi_trial_winner.bend as F

def event(+d: W.Dec<Nat>, +n: Nat) -> {F.event(n, d) == L.request(d, n) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{tag, SCon{c, rest}}:
      {==}
    case W.Got{tag, SNil{}}:
      match n:
        case 0n:
          L.trial_winner_entry_refines(0n, tag)
        case 1n:
          L.trial_winner_entry_refines(1n, tag)
        case 2n:
          L.trial_winner_entry_refines(2n, tag)
        case 3n+more:
          {==}

def standing(+d: W.Dec<Nat>) -> {F.standing(d) == L.wire(d) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{n, rest}:
      event(W.get_nat(rest), n)

def L.trial_winner_wire_domain(input):
  standing(W.get_nat(input))
