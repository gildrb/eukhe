import Base
import ../../bend/request_owner.bend as R

def fits(budget: Nat, spent: Nat) -> Bool:
  match budget:
    case 0n:
      match spent:
        case 0n:
          True{}
        case 1n+s:
          False{}
    case 1n+b:
      match spent:
        case 0n:
          True{}
        case 1n+s:
          fits(b, s)

def retry.go(ok: Bool, cut: R.Cut, attempt: Nat) -> R.Action:
  match ok:
    case True{}:
      R.Retry{cut, Nat.add(attempt, 1n)}
    case False{}:
      R.End{cut}

def retry(cut: R.Cut, +attempt: Nat, max_retries: Nat) -> R.Action:
  retry.go(fits(max_retries, attempt), cut, attempt)

def resumable.go(ok: Bool, cut: R.Cut, attempt: Nat, max_retries: Nat) -> R.Action:
  match ok:
    case True{}:
      R.Go{}
    case False{}:
      retry(cut, attempt, max_retries)

def decide(mode: R.Mode, dedup: R.Dedup, sends: Nat, resends: Nat, attempt: Nat, max_retries: Nat) -> R.Action:
  match mode dedup:
    case R.Stop{} _:
      match sends:
        case 0n:
          R.Silent{}
        case 1n+s:
          R.End{R.CutStopped{}}
    case R.Resume{} R.Undeclared{}:
      match sends:
        case 0n:
          R.Go{}
        case 1n+s:
          retry(R.CutUndeclared{}, attempt, max_retries)
    case R.Resume{} R.Lasting{}:
      match sends:
        case 0n:
          R.Go{}
        case 1n+s:
          resumable.go(fits(resends, 1n+s), R.CutCapped{}, attempt, max_retries)
