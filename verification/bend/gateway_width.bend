import Base

type Measure is Data:
  Display{}
  Chars{}

def cell.sum(c: List<&2, Nat>) -> Nat:
  match c:
    case Nil{}:
      0n
    case w <> rest:
      Nat.add(w, cell.sum(rest))

def cell.m(m: Measure, c: List<&2, Nat>) -> Nat:
  match m:
    case Display{}:
      cell.sum(c)
    case Chars{}:
      List.length(&2, Nat, c)

def get.w(row: List<&2, List<&2, Nat>>, +m: Measure, i: Nat) -> Nat:
  match row:
    case Nil{}:
      0n
    case c <> rest:
      match i:
        case 0n:
          cell.m(m, c)
        case 1n+p:
          get.w(rest, m, p)

def col.w(rows: List<&2, List<&2, List<&2, Nat>>>, +m: Measure, +i: Nat) -> Nat:
  match rows:
    case Nil{}:
      0n
    case r <> rest:
      Nat.max(get.w(r, m, i), col.w(rest, m, i))

def widths(k: Nat, +m: Measure, +rows: List<&2, List<&2, List<&2, Nat>>>, +i: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      Nil{}
    case 1n+p:
      col.w(rows, m, i) <> widths(p, m, rows, 1n+i)

def pad(+c: Nat, w: Nat) -> Nat:
  Nat.add(c, Nat.sub(w, c))

def line(k: Nat, +m: Measure, +rows: List<&2, List<&2, List<&2, Nat>>>, +row: List<&2, List<&2, Nat>>, +i: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      [get.w(row, m, i)]
    case 1n+p:
      pad(get.w(row, m, i), col.w(rows, m, i)) <> line(p, m, rows, row, 1n+i)

def cols(rows: List<&2, List<&2, List<&2, Nat>>>) -> Nat:
  match rows:
    case Nil{}:
      0n
    case r <> rest:
      Nat.max(List.length(&2, List<&2, Nat>, r), cols(rest))

def table.go(rs: List<&2, List<&2, List<&2, Nat>>>, +k: Nat, +m: Measure, +rows: List<&2, List<&2, List<&2, Nat>>>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      line(k, m, rows, r, 0n) <> table.go(rest, k, m, rows)

def table(+m: Measure, +rows: List<&2, List<&2, List<&2, Nat>>>) -> List<&2, List<&2, Nat>>:
  table.go(rows, Nat.sub(cols(rows), 1n), m, rows)

def Ones.cell(c: List<&2, Nat>) -> Data:
  match c:
    case Nil{}:
      Unit
    case w <> rest:
      Sigma<&2, &2, {w == 1n : Nat}, x => Ones.cell(rest)>

def Ones.row(row: List<&2, List<&2, Nat>>) -> Data:
  match row:
    case Nil{}:
      Unit
    case c <> rest:
      Sigma<&2, &2, Ones.cell(c), x => Ones.row(rest)>

def Ones.rows(rows: List<&2, List<&2, List<&2, Nat>>>) -> Data:
  match rows:
    case Nil{}:
      Unit
    case r <> rest:
      Sigma<&2, &2, Ones.row(r), x => Ones.rows(rest)>

def pads.at(rest: List<&2, Nat>, w: Nat, +row: List<&2, List<&2, Nat>>, +i: Nat) -> List<&2, Nat>:
  match rest:
    case Nil{}:
      Nil{}
    case v <> more:
      Nat.sub(w, get.w(row, Display{}, i)) <> pads.at(more, v, row, 1n+i)

def pads.row(ws: List<&2, Nat>, +row: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match ws:
    case Nil{}:
      Nil{}
    case w <> rest:
      pads.at(rest, w, row, 0n)

def pads.all(rs: List<&2, List<&2, List<&2, Nat>>>, +ws: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      pads.row(ws, r) <> pads.all(rest, ws)

type Lay is Data:
  Lay{widths: List<&2, Nat>, pads: List<&2, List<&2, Nat>>}

def Lay.widths(l: Lay) -> List<&2, Nat>:
  match l:
    case Lay{w, p}:
      w

def Lay.pads(l: Lay) -> List<&2, List<&2, Nat>>:
  match l:
    case Lay{w, p}:
      p

def layout(+rows: List<&2, List<&2, List<&2, Nat>>>) -> Lay:
  +ws = widths(cols(rows), Display{}, rows, 0n)
  Lay{ws, pads.all(rows, ws)}
