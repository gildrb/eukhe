import Base
import ../bend/compact_deadline.bend as D
import ../bend/ffi_compact_deadline.bend as F
import ../bend/wire.bend as W

law compact_deadline_cancel:
  for expired: Bool
  for automatic: Bool
  for checkpoint: Maybe<&2, D.Checkpoint>
  {D.decide(True{}, expired, automatic, checkpoint) == D.Cancel{} : D.Decision}

law compact_deadline_proceed:
  for automatic: Bool
  for checkpoint: Maybe<&2, D.Checkpoint>
  {D.decide(False{}, False{}, automatic, checkpoint) == D.Proceed{} : D.Decision}

def fits(checkpoint: Maybe<&2, D.Checkpoint>) -> Bool:
  match checkpoint:
    case None{}:
      False{}
    case Some{D.Checkpoint{original, +replacement, allowance, preserves, omissions_marked}}:
      Nat.is_le(replacement, allowance) && Nat.is_lt(replacement, original) && preserves && omissions_marked

def expired_result(result: D.Decision, eligible: Bool) -> Type:
  match result:
    case D.Recover{}:
      {eligible == True{} : Bool}
    case D.DeadlineFailure{}:
      {eligible == False{} : Bool}
    case D.Proceed{}:
      Empty
    case D.Cancel{}:
      Empty

law compact_deadline_expired:
  for +automatic: Bool
  for +checkpoint: Maybe<&2, D.Checkpoint>
  expired_result(D.decide(False{}, True{}, automatic, checkpoint), automatic && fits(checkpoint))

type Frame is Data:
  InvalidFrame{}
  ValidFrame{checkpoint: Maybe<&2, D.Checkpoint>}

def retention(original: Nat, replacement: Nat, allowance: Nat, preserves: Bool, d: W.Dec<Bool>) -> Frame:
  match d:
    case W.Got{omissions_marked, SNil{}}:
      ValidFrame{Some{D.Checkpoint{original, replacement, allowance, preserves, omissions_marked}}}
    case _:
      InvalidFrame{}

def retained(original: Nat, replacement: Nat, allowance: Nat, d: W.Dec<Bool>) -> Frame:
  match d:
    case W.Got{preserved, rest}:
      retention(original, replacement, allowance, preserved, W.get_bool(rest))
    case W.Bad{}:
      InvalidFrame{}

def triple(fields: W.Dec<List<&2, Nat>>) -> Frame:
  match fields:
    case W.Got{[original, replacement, allowance], rest}:
      retained(original, replacement, allowance, W.get_bool(rest))
    case _:
      InvalidFrame{}

def frame(tag: W.Dec<Nat>) -> Frame:
  match tag:
    case W.Got{0n, SNil{}}:
      ValidFrame{None{}}
    case W.Got{1n, rest}:
      triple(W.get_list(~Nat, ~W.get_nat, SCon{'3', SCon{',', rest}}))
    case _:
      InvalidFrame{}

def tag(result: D.Decision) -> String:
  match result:
    case D.Cancel{}:
      "0,"
    case D.Proceed{}:
      "1,"
    case D.Recover{}:
      "2,"
    case D.DeadlineFailure{}:
      "3,"

def reply(c: Bool, e: Bool, a: Bool, request: Frame) -> String:
  match request:
    case ValidFrame{checkpoint}:
      tag(D.decide(c, e, a, checkpoint))
    case InvalidFrame{}:
      "E compact_deadline: malformed request"

def flag(value: Bool, tail: String) -> String:
  SCon{Bool.pick(Char, value, 'T', 'F'), tail}

law compact_deadline_wire:
  for +c: Bool
  for +e: Bool
  for +a: Bool
  for +tail: String
  {F.ffi(flag(c, flag(e, flag(a, tail)))) == reply(c, e, a, frame(W.get_nat(tail))) : String}

def invalid(request: Frame) -> Bool:
  match request:
    case InvalidFrame{}:
      True{}
    case ValidFrame{_}:
      False{}

def malformed(n: Nat, d: W.Dec<Bool>) -> Bool:
  match n d:
    case 0n W.Got{_, rest}:
      invalid(frame(W.get_nat(rest)))
    case 1n+m W.Got{_, rest}:
      malformed(m, W.get_bool(rest))
    case _ W.Bad{}:
      True{}

law compact_deadline_malformed:
  for +input: String
  for bad: {malformed(2n, W.get_bool(input)) == True{} : Bool}
  {F.ffi(input) == "E compact_deadline: malformed request" : String}
