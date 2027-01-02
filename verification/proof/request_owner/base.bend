import Base
import ../../bend/request_owner.bend as R
import ../../spec/request_owner/owner.bend as S
import ../../laws/request_owner.bend as L

def fits_same(+budget: Nat, +spent: Nat) -> {R.within(budget, spent) == S.fits(budget, spent) : Bool}:
  match budget:
    case 0n:
      match spent:
        case 0n:
          {==}
        case 1n+s:
          {==}
    case 1n+b:
      match spent:
        case 0n:
          {==}
        case 1n+s:
          fits_same(b, s)

def bounded_same(ok: Bool, +cut: R.Cut, +attempt: Nat) -> {R.bounded.go(ok, cut, attempt) == S.retry.go(ok, cut, attempt) : R.Action}:
  match ok:
    case True{}:
      {==}
    case False{}:
      {==}

def resumable_same(ok: Bool, +cut: R.Cut, +attempt: Nat, +max_retries: Nat) -> {R.resumable.go(ok, cut, attempt, max_retries) == S.resumable.go(ok, cut, attempt, max_retries) : R.Action}:
  match ok:
    case True{}:
      {==}
    case False{}:
      %Equal.sym(Bool, R.within(max_retries, attempt), S.fits(max_retries, attempt), fits_same(max_retries, attempt)) : {R.bounded.go(_, cut, attempt) == S.retry.go(S.fits(max_retries, attempt), cut, attempt) : R.Action}
      bounded_same(S.fits(max_retries, attempt), cut, attempt)

def bounded_never_sends(ok: Bool, cut: R.Cut, attempt: Nat) -> {L.sends_now(R.bounded.go(ok, cut, attempt)) == False{} : Bool}:
  match ok:
    case True{}:
      {==}
    case False{}:
      {==}

def decide_same(+mode: R.Mode, +dedup: R.Dedup, +sends: Nat, +resends: Nat, +attempt: Nat, +max_retries: Nat) -> {R.decide(mode, dedup, sends, resends, attempt, max_retries) == S.decide(mode, dedup, sends, resends, attempt, max_retries) : R.Action}:
  match mode dedup:
    case R.Stop{} _:
      match sends:
        case 0n:
          {==}
        case 1n+s:
          {==}
    case R.Resume{} R.Undeclared{}:
      match sends:
        case 0n:
          {==}
        case 1n+s:
          %Equal.sym(Bool, R.within(max_retries, attempt), S.fits(max_retries, attempt), fits_same(max_retries, attempt)) : {R.bounded.go(_, R.CutUndeclared{}, attempt) == S.retry.go(S.fits(max_retries, attempt), R.CutUndeclared{}, attempt) : R.Action}
          bounded_same(S.fits(max_retries, attempt), R.CutUndeclared{}, attempt)
    case R.Resume{} R.Lasting{}:
      match sends:
        case 0n:
          {==}
        case 1n+s:
          %Equal.sym(Bool, R.within(resends, 1n+s), S.fits(resends, 1n+s), fits_same(resends, 1n+s)) : {R.resumable.go(_, R.CutCapped{}, attempt, max_retries) == S.resumable.go(S.fits(resends, 1n+s), R.CutCapped{}, attempt, max_retries) : R.Action}
          resumable_same(S.fits(resends, 1n+s), R.CutCapped{}, attempt, max_retries)
