import Base
import ../bend/verify.bend as V
import ../bend/strength.bend as St
import ../bend/probe_schedule.bend as P
import ../bend/ffi_probe_schedule.bend as F
import ../bend/wire.bend as W

def slot(attempted: Nat) -> Bool:
  match attempted:
    case 0n:
      True{}
    case 1n:
      True{}
    case 2n+more:
      False{}

def eligible(passing: Bool, refuted: Bool, automatic: Bool, has_command: Bool, attempted: Nat) -> Bool:
  match passing refuted automatic:
    case True{} False{} False{}:
      slot(attempted)
    case True{} False{} True{}:
      has_command && slot(attempted)
    case _ _ _:
      False{}

def passed(ended: V.Label) -> Bool:
  match ended:
    case V.Verified{}:
      True{}
    case V.Passed{}:
      True{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}

law probe_schedule_eligible_iff:
  for +ended: V.Label
  for +refuted: Bool
  for +automatic: Bool
  for +has_command: Bool
  for +attempted: Nat
  {P.launch(ended, refuted, automatic, has_command, attempted) == eligible(passed(ended), refuted, automatic, has_command, attempted) : Bool}

def passed_after_strength(label: St.Label) -> Bool:
  match label:
    case St.Verified{}:
      True{}
    case St.Passed{}:
      True{}
    case St.Uncertified{}:
      True{}
    case St.Failed{}:
      False{}
    case St.Unverified{}:
      False{}

law probe_schedule_strength_independent:
  for +ended: V.Label
  for +refuted: Bool
  for +automatic: Bool
  for +has_command: Bool
  for +attempted: Nat
  for now: Nat
  for gauges: List<&2, St.Gauge>
  {P.launch(ended, refuted, automatic, has_command, attempted) == eligible(passed_after_strength(St.label(ended, now, gauges)), refuted, automatic, has_command, attempted) : Bool}

def malformed() -> String:
  "E probe_schedule: malformed request"

def flag(input: String, next: Bool -> String -> String) -> String:
  match input:
    case SNil{}:
      malformed()
    case SCon{+c, rest}:
      +yes = Char.is_eq(c, 'T')
      Bool.pick(String, yes || Char.is_eq(c, 'F'), next(yes, rest), malformed())

def answer(passing: Bool, refuted: Bool, automatic: Bool, has_command: Bool, count: W.Dec<Nat>) -> String:
  match count:
    case W.Got{n, SNil{}}:
      Bool.pick(String, eligible(passing, refuted, automatic, has_command, n), "T", "F")
    case _:
      malformed()

def fields(passing: Bool, input: String) -> String:
  flag(input, refuted => s =>
    flag(s, automatic => t =>
      flag(t, has_command => u =>
        answer(passing, refuted, automatic, has_command, W.get_nat(u)))))

def wire(first: W.Dec<Nat>) -> String:
  match first:
    case W.Got{+tag, rest}:
      Bool.pick(String, Nat.is_le(tag, 3n), fields(Nat.is_eq(tag, 0n) || Nat.is_eq(tag, 3n), rest), malformed())
    case W.Bad{}:
      malformed()

law probe_schedule_wire_domain:
  for +input: String
  {F.ffi(input) == wire(W.get_nat(input)) : String}
