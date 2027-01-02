import Base
import ../../laws/probe_schedule.bend as L
import ../../bend/verify.bend as V

def slot(+n: Nat) -> {Nat.is_lt(n, 2n) == L.slot(n) : Bool}:
  match n:
    case 0n:
      {==}
    case 1n:
      {==}
    case 2n:
      {==}
    case 3n+more:
      {==}

def passing(+refuted: Bool, +automatic: Bool, +has_command: Bool, +n: Nat) ->
  {Bool.not(refuted) && (Bool.not(automatic) || has_command) && Nat.is_lt(n, 2n) == L.eligible(True{}, refuted, automatic, has_command, n) : Bool}:
  match refuted automatic:
    case True{} _:
      {==}
    case False{} False{}:
      slot(n)
    case False{} True{}:
      Equal.cong(Bool, Bool, b => has_command && b, Nat.is_lt(n, 2n), L.slot(n), slot(n))

def L.probe_schedule_eligible_iff(ended, refuted, automatic, has_command, attempted):
  match ended:
    case V.Verified{}:
      passing(refuted, automatic, has_command, attempted)
    case V.Passed{}:
      passing(refuted, automatic, has_command, attempted)
    case V.Failed{}:
      {==}
    case V.Unverified{}:
      {==}
