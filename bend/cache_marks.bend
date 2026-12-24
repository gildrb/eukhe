import Base

def marks() -> Nat:
  4n

def marked_max() -> Nat:
  3n

def excess.of(over: Bool, +marked: Nat) -> Maybe<&2, String>:
  match over:
    case True{}:
      Some{String.concat(["Too many cache breakpoints: the request marks ", Nat.show(marked), " blocks, at most ", Nat.show(marked_max()), " are allowed"])}
    case False{}:
      None{}

def excess(+marked: Nat) -> Maybe<&2, String>:
  excess.of(Nat.is_lt(marked_max(), marked), marked)

def grant.go(wants: List<&2, Bool>, free: Nat) -> List<&2, Bool>:
  match wants:
    case Nil{}:
      Nil{}
    case w <> t:
      match w:
        case False{}:
          False{} <> grant.go(t, free)
        case True{}:
          match free:
            case 0n:
              False{} <> grant.go(t, 0n)
            case 1n+f:
              True{} <> grant.go(t, f)

def grant(+placed: Nat, wants: List<&2, Bool>) -> List<&2, Bool>:
  grant.go(wants, Nat.sub(marks(), placed))
