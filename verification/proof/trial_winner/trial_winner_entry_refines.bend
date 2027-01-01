import Base
import ../../laws/trial_winner.bend as L
import ../../bend/ffi_trial_winner.bend as F

def saturated(n: Nat) -> {2n == Nat.min(2n+n, 2n) : Nat}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      {==}

def tied(n: Nat, +event: Nat) -> {F.dispatch(2n, event) == L.expected(2n+n, event) : String}:
  match event:
    case 0n:
      {==}
    case 1n:
      {==}
    case 2n:
      {==}
    case 3n:
      {==}
    case 4n:
      {==}
    case 5n:
      {==}
    case 6n:
      {==}
    case 7n:
      {==}
    case 8n+rest:
      {==}

def L.trial_winner_entry_refines(n, event):
  match n event:
    case 0n 0n:
      {==}
    case 0n 1n:
      {==}
    case 0n 2n:
      {==}
    case 0n 3n:
      {==}
    case 0n 4n:
      {==}
    case 0n 5n:
      {==}
    case 0n 6n:
      {==}
    case 0n 7n:
      {==}
    case 0n 8n+rest:
      {==}
    case 1n 0n:
      {==}
    case 1n 1n:
      {==}
    case 1n 2n:
      {==}
    case 1n 3n:
      {==}
    case 1n 4n:
      {==}
    case 1n 5n:
      {==}
    case 1n 6n:
      {==}
    case 1n 7n:
      {==}
    case 1n 8n+rest:
      {==}
    case 2n++more +tag:
      %saturated(more) : {F.dispatch(_, tag) == L.expected(2n+more, tag) : String}
      tied(more, tag)
