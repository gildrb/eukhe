import Base
import ../../bend/stop.bend as S

def cut_pick(text: Bool, spent: Bool, cuttable: Bool) -> S.Pick:
  match text:
    case False{}:
      S.Goes{S.LengthStop{}}
    case True{}:
      match spent:
        case False{}:
          S.Stands{}
        case True{}:
          match cuttable:
            case True{}:
              S.Goes{S.LengthStop{}}
            case False{}:
              S.Drops{}

def pick(f: S.Facts) -> S.Pick:
  match f:
    case S.Facts{cut, text, broken, pending, spent, cuttable}:
      match cut:
        case True{}:
          cut_pick(text, spent, cuttable)
        case False{}:
          match text:
            case False{}:
              S.Goes{S.EmptyStop{}}
            case True{}:
              match broken:
                case True{}:
                  S.Goes{S.MarkupStop{}}
                case False{}:
                  S.Stands{}

def ran_out(+window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat) -> Bool:
  match window:
    case 0n:
      True{}
    case 1n+w:
      Bool.and(Nat.is_lt(out, catalog), Nat.is_le(1n+w, Nat.add(Nat.add(prompt, out), 8192n)))

def full(+window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat, cuttable: Bool) -> Bool:
  Bool.and(cuttable, ran_out(window, catalog, prompt, out))

def facts(cut: Bool, text: Bool, broken: Bool, pending: Bool, +window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat, cuttable: Bool) -> S.Facts:
  S.Facts{cut, text, broken, pending, ran_out(window, catalog, prompt, out), cuttable}

def round_text(left: Nat, +max: Nat) -> String:
  match left:
    case 0n:
      String.concat(["Harness note: no tool round remains in this turn (maxToolRounds ", Nat.show(max), "): a tool call now ends the turn unfinished at the cap. End with a final answer that states what is done and exactly what remains."])
    case 1n:
      String.concat(["Harness note: 1 tool round remains in this turn (maxToolRounds ", Nat.show(max), "). Use it for the remaining work; if the work cannot finish in it, end with a final answer that states what is done and exactly what remains."])
    case 2n+p:
      String.concat(["Harness note: ", Nat.show(2n+p), " tool rounds remain in this turn (maxToolRounds ", Nat.show(max), "). Use them for the remaining work; if the work cannot finish in them, end with a final answer that states what is done and exactly what remains."])

def round_at(near: Bool, +left: Nat, +max: Nat) -> Maybe<&2, String>:
  match near:
    case True{}:
      Some{round_text(left, max)}
    case False{}:
      None{}

def rounds(+max: Nat, +done: Nat) -> Maybe<&2, String>:
  +left = Nat.sub(Nat.sub(max, 1n), done)
  round_at(Nat.is_le(left, 10n), left, max)

def rung_left(shrink: Bool, lower: Bool, +n: Nat, +long: Nat) -> Bool:
  Bool.or(shrink, Bool.or(Nat.is_lt(n, long), Bool.and(lower, Nat.is_eq(n, long))))

def go_if(b: Bool) -> S.Verdict:
  match b:
    case True{}:
      S.Continue{}
    case False{}:
      S.Pass{}

def cut_verdict(text: Bool, spent: Bool, cuttable: Bool) -> S.Verdict:
  match text:
    case False{}:
      S.Continue{}
    case True{}:
      match spent:
        case False{}:
          S.Yield{}
        case True{}:
          match cuttable:
            case True{}:
              S.Continue{}
            case False{}:
              S.Drop{}

def verdict(d: S.Dir, f: S.Facts) -> S.Verdict:
  match d:
    case S.LengthStop{}:
      match f:
        case S.Facts{cut, text, broken, pending, spent, cuttable}:
          match cut:
            case True{}:
              cut_verdict(text, spent, cuttable)
            case False{}:
              S.Pass{}
    case S.EmptyStop{}:
      match f:
        case S.Facts{cut, text, broken, pending, spent, cuttable}:
          match text:
            case True{}:
              S.Pass{}
            case False{}:
              S.Continue{}
    case S.MarkupStop{}:
      match f:
        case S.Facts{cut, text, broken, pending, spent, cuttable}:
          go_if(broken)
    case S.PendingWork{}:
      match f:
        case S.Facts{cut, text, broken, pending, spent, cuttable}:
          match pending:
            case True{}:
              S.Yield{}
            case False{}:
              S.Pass{}

def empty_cap() -> Nat:
  3n
