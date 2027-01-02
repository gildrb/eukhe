import Base
import ./wire.bend as W
import ./review.bend as R

def answer(disposition: R.Disposition) -> String:
  match disposition:
    case R.KeepReview{}:
      W.put_nat(0n, "")
    case R.CarryReview{}:
      W.put_nat(1n, "")
    case R.RetireReview{}:
      W.put_nat(2n, "")

def malformed() -> String:
  W.err("review: malformed request")

def settled(same_input: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{ended, SNil{}}:
      answer(R.decide(same_input, ended))
    case _:
      malformed()

def same_input(d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{same, rest}:
      settled(same, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  same_input(W.get_bool(input))
