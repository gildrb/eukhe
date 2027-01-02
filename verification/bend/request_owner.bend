import Base

type Mode is Data:
  Resume{}
  Stop{}

type Dedup is Data:
  Undeclared{}
  Lasting{}

type Cut is Data:
  CutUndeclared{}
  CutCapped{}
  CutStopped{}

type Action is Data:
  Go{}
  Retry{cut: Cut, next: Nat}
  End{cut: Cut}
  Silent{}

def within(budget: Nat, spent: Nat) -> Bool:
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
          within(b, s)

def bounded.go(ok: Bool, cut: Cut, attempt: Nat) -> Action:
  match ok:
    case True{}:
      Retry{cut, Nat.add(attempt, 1n)}
    case False{}:
      End{cut}

def bounded(cut: Cut, +attempt: Nat, max_retries: Nat) -> Action:
  bounded.go(within(max_retries, attempt), cut, attempt)

def resumable.go(ok: Bool, cut: Cut, attempt: Nat, max_retries: Nat) -> Action:
  match ok:
    case True{}:
      Go{}
    case False{}:
      bounded(cut, attempt, max_retries)

def interrupted(dedup: Dedup, sends: Nat, resends: Nat, attempt: Nat, max_retries: Nat) -> Action:
  match dedup:
    case Undeclared{}:
      bounded(CutUndeclared{}, attempt, max_retries)
    case Lasting{}:
      resumable.go(within(resends, sends), CutCapped{}, attempt, max_retries)

def decide(mode: Mode, dedup: Dedup, sends: Nat, resends: Nat, attempt: Nat, max_retries: Nat) -> Action:
  match mode:
    case Stop{}:
      match sends:
        case 0n:
          Silent{}
        case 1n+s:
          End{CutStopped{}}
    case Resume{}:
      match sends:
        case 0n:
          Go{}
        case 1n+s:
          interrupted(dedup, 1n+s, resends, attempt, max_retries)
