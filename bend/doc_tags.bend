import Base

type Row is Data:
  Row{n: Nat, x: Nat}

type Shown is Data:
  Shown{tag: List<&2, Nat>, rows: List<&2, Row>}

def Shown.tag(s: Shown) -> List<&2, Nat>:
  match s:
    case Shown{t, rs}:
      t

def Shown.rows(s: Shown) -> List<&2, Row>:
  match s:
    case Shown{t, rs}:
      rs

type Op is Data:
  Read{sel: List<&2, Bool>}
  Grep{sel: List<&2, Bool>, later: List<&2, Nat>}

def keep(b: Bool, +r: Row, rs: List<&2, Row>) -> List<&2, Row>:
  match b:
    case True{}:
      r <> rs
    case False{}:
      rs

def rows(ts: List<&2, Nat>, sel: List<&2, Bool>, +n: Nat) -> List<&2, Row>:
  match ts:
    case Nil{}:
      Nil{}
    case x <> rest:
      match sel:
        case Nil{}:
          Nil{}
        case s <> more:
          keep(s, Row{n, x}, rows(rest, more, 1n+n))

def show(+t: List<&2, Nat>, op: Op) -> Shown:
  match op:
    case Read{sel}:
      Shown{t, rows(t, sel, 1n)}
    case Grep{sel, later}:
      Shown{t, rows(t, sel, 1n)}

def is_line(t: List<&2, Nat>, n: Nat, +x: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+m:
      Maybe.default(&2, Bool, Maybe.bind(&2, Nat, Bool, List.get(&2, Nat, t, m), y => Some{Nat.is_eq(y, x)}), False{})

def from_text(+t: List<&2, Nat>, rs: List<&2, Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> more:
      match r:
        case Row{n, x}:
          Bool.and(is_line(t, n, x), from_text(t, more))

type Scan is Data:
  Part{}
  Whole{utf8: Bool}

type Fate is Data:
  Tagged{}
  OverLimit{}
  NotUtf8{}

def fate.whole(u: Bool) -> Fate:
  match u:
    case True{}:
      Tagged{}
    case False{}:
      NotUtf8{}

def fate(s: Scan) -> Fate:
  match s:
    case Part{}:
      OverLimit{}
    case Whole{u}:
      fate.whole(u)

def fates(ss: List<&2, Scan>) -> List<&2, Fate>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      fate(s) <> fates(rest)
