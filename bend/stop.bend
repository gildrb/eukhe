import Base

type Facts is Data:
  Facts{cut: Bool, text: Bool, broken: Bool, pending: Bool, spent: Bool, cuttable: Bool}

type Dir is Data:
  LengthStop{}
  EmptyStop{}
  MarkupStop{}
  PendingWork{}

type Verdict is Data:
  Pass{}
  Continue{}
  Yield{}
  Drop{}

type Pick is Data:
  Stands{}
  Goes{d: Dir}
  Drops{}

def on(b: Bool) -> Verdict:
  match b:
    case True{}:
      Continue{}
    case False{}:
      Pass{}

def hold(b: Bool) -> Verdict:
  match b:
    case True{}:
      Yield{}
    case False{}:
      Pass{}

def Facts.cut(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      cut

def Facts.text(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      text

def Facts.broken(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      broken

def Facts.pending(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      pending

def Facts.spent(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      spent

def Facts.cuttable(f: Facts) -> Bool:
  match f:
    case Facts{cut, text, broken, pending, spent, cuttable}:
      cuttable

def cut.spent(cuttable: Bool) -> Verdict:
  match cuttable:
    case True{}:
      Continue{}
    case False{}:
      Drop{}

def cut.at(text: Bool, spent: Bool, cuttable: Bool) -> Verdict:
  match text:
    case True{}:
      match spent:
        case True{}:
          cut.spent(cuttable)
        case False{}:
          Yield{}
    case False{}:
      Continue{}

def length(cut: Bool, text: Bool, spent: Bool, cuttable: Bool) -> Verdict:
  match cut:
    case True{}:
      cut.at(text, spent, cuttable)
    case False{}:
      Pass{}

def verdict(d: Dir, +f: Facts) -> Verdict:
  match d:
    case LengthStop{}:
      length(Facts.cut(f), Facts.text(f), Facts.spent(f), Facts.cuttable(f))
    case EmptyStop{}:
      on(Bool.not(Facts.text(f)))
    case MarkupStop{}:
      on(Facts.broken(f))
    case PendingWork{}:
      hold(Facts.pending(f))

def stack() -> List<&2, Dir>:
  [LengthStop{}, EmptyStop{}, MarkupStop{}, PendingWork{}]

def pick(v: Verdict, d: Dir, next: Unit -> Pick) -> Pick:
  match v:
    case Pass{}:
      next(Unit{})
    case Continue{}:
      Goes{d}
    case Yield{}:
      Stands{}
    case Drop{}:
      Drops{}

def walk.go(ds: List<&2, Dir>, +f: Facts) -> Pick:
  match ds:
    case Nil{}:
      Stands{}
    case +d <> rest:
      pick(verdict(d, f), d, u => walk.go(rest, f))

def walk(+f: Facts) -> Pick:
  walk.go(stack(), f)

def empty_cap() -> Nat:
  3n

def low() -> Nat:
  10n

def left(+max: Nat, +done: Nat) -> Nat:
  Nat.sub(Nat.sub(max, 1n), done)

def rounds.text(left: Nat, +max: Nat) -> String:
  match left:
    case 0n:
      String.concat(["Harness note: no tool round remains in this turn (maxToolRounds ", Nat.show(max), "): a tool call now ends the turn unfinished at the cap. End with a final answer that states what is done and exactly what remains."])
    case 1n:
      String.concat(["Harness note: 1 tool round remains in this turn (maxToolRounds ", Nat.show(max), "). Use it for the remaining work; if the work cannot finish in it, end with a final answer that states what is done and exactly what remains."])
    case 2n+p:
      String.concat(["Harness note: ", Nat.show(2n+p), " tool rounds remain in this turn (maxToolRounds ", Nat.show(max), "). Use them for the remaining work; if the work cannot finish in them, end with a final answer that states what is done and exactly what remains."])

def rounds.at(near: Bool, +left: Nat, +max: Nat) -> Maybe<&2, String>:
  match near:
    case True{}:
      Some{rounds.text(left, max)}
    case False{}:
      None{}

def rounds(+max: Nat, +done: Nat) -> Maybe<&2, String>:
  +l = left(max, done)
  rounds.at(Nat.is_le(l, low()), l, max)
