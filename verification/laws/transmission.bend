import Base
import ./base.bend as B
import ../bend/wire.bend as W
import ../bend/ffi_transmission.bend as F

def transmission.status(status: Maybe<&2, Nat>) -> String:
  match status:
    case None{}:
      "0,"
    case Some{n}:
      "1," ++ W.put_nat(n, "")

def transmission.fits(status: Maybe<&2, Nat>) -> Bool:
  match status:
    case None{}:
      True{}
    case Some{n}:
      B.wire_fits(n)

def transmission.request(durable: Bool, primary: Bool, candidate: Bool, unsent: Bool, emitted: Bool, status: Maybe<&2, Nat>) -> String:
  W.put_bool(durable, W.put_bool(primary, W.put_bool(candidate,
    W.put_bool(unsent, W.put_bool(emitted, transmission.status(status))))))

def transmission.uncertain(status: Maybe<&2, Nat>) -> Bool:
  match status:
    case None{}:
      True{}
    case Some{+n}:
      Nat.is_lt(n, 400n) || Nat.is_ge(n, 500n)

def transmission.reply(durable: Bool, primary: Bool, candidate: Bool, unsent: Bool, emitted: Bool, status: Maybe<&2, Nat>) -> String:
  unknown = Bool.not(unsent) && transmission.uncertain(status)
  Bool.pick(String, durable && (primary || candidate || emitted || unknown), "F", "T")

law transmission_entry_admission:
  for +durable: Bool
  for +primary: Bool
  for +candidate: Bool
  for +unsent: Bool
  for +emitted: Bool
  for +status: Maybe<&2, Nat>
  for fits: {transmission.fits(status) == True{} : Bool}
  {F.ffi(transmission.request(durable, primary, candidate, unsent, emitted, status)) ==
    transmission.reply(durable, primary, candidate, unsent, emitted, status) : String}

def transmission.last(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{_, SNil{}}:
      True{}
    case _:
      False{}

def transmission.optional(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{0n, SNil{}}:
      True{}
    case W.Got{1n, tail}:
      transmission.last(W.get_nat(tail))
    case _:
      False{}

def transmission.frame(n: Nat, input: String) -> Bool:
  match n input:
    case 0n rest:
      transmission.optional(W.get_nat(rest))
    case 1n+k SNil{}:
      False{}
    case 1n+k SCon{+c, rest}:
      (Char.is_eq(c, 'T') || Char.is_eq(c, 'F')) && transmission.frame(k, rest)

def transmission.framed(valid: Bool, +reply: String) -> Type:
  Bool.pick(Type, valid, {reply == "T" : String} | {reply == "F" : String},
    &why: String -> {reply == SCon{'E', SCon{' ', why}} : String})

law transmission_wire_domain:
  for +input: String
  transmission.framed(transmission.frame(5n, input), F.ffi(input))
