import Base
import ./wire.bend as W
import ./budget_owner.bend as B

def err() -> String:
  W.err("budget_owner: malformed request")

def flag_of(tag: Nat) -> Maybe<&2, Bool>:
  match tag:
    case 0n:
      Some{False{}}
    case 1n:
      Some{True{}}
    case 2n+p:
      None{}

def finish(ok: Bool, keyed: Maybe<&2, Bool>, amount: Nat) -> String:
  match ok:
    case True{}:
      match keyed:
        case Some{yes}:
          W.put_nat(B.lost_amount(yes, amount), "")
        case None{}:
          err()
    case False{}:
      err()

def parse_amount(keyed: Maybe<&2, Bool>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{amount, rest}:
      finish(W.end(rest), keyed, amount)
    case W.Bad{}:
      err()

def parse_keyed(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{flag_tag, rest}:
      parse_amount(flag_of(flag_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_op(tag: Nat, rest: String) -> String:
  match tag:
    case 0n:
      parse_keyed(W.get_nat(rest))
    case 1n+p:
      err()

def read_tag(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{tag, rest}:
      parse_op(tag, rest)
    case W.Bad{}:
      err()

def ffi(input: String) -> String:
  read_tag(W.get_nat(input))
