import Base

type Scope is Data:
  Turn{}
  All{}

type Ev is Data:
  TurnStart{turn: Nat}
  Undo{}
  Diff{scope: Scope}

type St is Data:
  St{live: List<&2, Nat>, base: Maybe<&2, Nat>}

type Act is Data:
  Took{}
  Restore{turn: Nat}
  Refused{}
  Compare{turn: Nat}
  NoSnapshot{}

def compare(m: Maybe<&2, Nat>) -> Act:
  match m:
    case None{}:
      NoSnapshot{}
    case Some{t}:
      Compare{t}

def newest(live: List<&2, Nat>) -> Maybe<&2, Nat>:
  match live:
    case Nil{}:
      None{}
    case Con{t, rest}:
      Some{t}

def keep_base(base: Maybe<&2, Nat>, t: Nat) -> Maybe<&2, Nat>:
  match base:
    case None{}:
      Some{t}
    case Some{b}:
      Some{b}

def step.undo(live: List<&2, Nat>, base: Maybe<&2, Nat>) -> St & Act:
  match live:
    case Nil{}:
      (St{Nil{}, base}, Refused{})
    case Con{t, rest}:
      (St{rest, base}, Restore{t})

def step.diff(+live: List<&2, Nat>, +base: Maybe<&2, Nat>, s: Scope) -> St & Act:
  match s:
    case Turn{}:
      (St{live, base}, compare(newest(live)))
    case All{}:
      (St{live, base}, compare(base))

def step(st: St, ev: Ev) -> St & Act:
  match st:
    case St{live, base}:
      match ev:
        case TurnStart{+t}:
          (St{t <> live, keep_base(base, t)}, Took{})
        case Undo{}:
          step.undo(live, base)
        case Diff{s}:
          step.diff(live, base, s)

type Row is Data:
  Row{before: Maybe<&2, Nat>, now: Maybe<&2, Nat>, held: Bool}

type Fix is Data:
  Keep{}
  Remove{}
  Write{}

type Seen is Data:
  Same{}
  Differs{}
  Skipped{}

def same(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a b:
    case None{} None{}:
      True{}
    case None{} Some{y}:
      False{}
    case Some{x} None{}:
      False{}
    case Some{x} Some{y}:
      Nat.is_eq(x, y)

def fix.changed(before: Maybe<&2, Nat>, changed: Bool) -> Fix:
  match before:
    case None{}:
      match changed:
        case False{}:
          Keep{}
        case True{}:
          Remove{}
    case Some{b}:
      match changed:
        case False{}:
          Keep{}
        case True{}:
          Write{}

def fix(r: Row) -> Fix:
  match r:
    case Row{+b, n, h}:
      match h:
        case True{}:
          Keep{}
        case False{}:
          fix.changed(b, Bool.not(same(b, n)))

def fixes(rows: List<&2, Row>) -> List<&2, Fix>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      fix(r) <> fixes(t)

def seen.of(f: Fix) -> Seen:
  match f:
    case Keep{}:
      Same{}
    case Remove{}:
      Differs{}
    case Write{}:
      Differs{}

def seen(r: Row) -> Seen:
  match r:
    case Row{b, n, h}:
      match h:
        case True{}:
          Skipped{}
        case False{}:
          seen.of(fix(Row{b, n, False{}}))

def seens(rows: List<&2, Row>) -> List<&2, Seen>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      seen(r) <> seens(t)
