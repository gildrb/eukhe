import Base

type Cell is Data:
  Cell{row: Nat, col: Nat}

type Rng is Data:
  Rng{start: Cell, end: Cell}

type Wrap is Data:
  Single{}
  Head{}
  Cont{}

type Row is Data:
  Row{wrap: Wrap, gs: List<&2, Nat>}

type Ev is Data:
  EvPress{at: Cell, time: Nat, gs: List<&2, Nat>}
  EvDrag{at: Cell, lo: Nat, hi: Nat}
  EvRelease{rows: List<&2, Row>}
  EvKey{}
  EvEsc{}
  EvWheel{}
  EvChanged{}

type Mode is Data:
  Idle{}
  Pressed{at: Cell}
  Selecting{anchor: Cell, head: Cell}
  Picked{r: Rng}
  Shown{r: Rng}

type Click is Data:
  Click{at: Cell, time: Nat, n: Nat}

type St is Data:
  St{mode: Mode, last: Maybe<&2, Click>}

type Pan is Data:
  PanNone{}
  PanUp{}
  PanDown{}

type Piece is Data:
  Piece{row: Nat, from: Nat, to: Nat, nl: Bool}

type Out is Data:
  Out{sel: Maybe<&2, Rng>, copy: Maybe<&2, List<&2, Piece>>, pan: Pan, eat: Bool}

type Res is Data:
  Res{st: St, out: Out}

def window() -> Nat:
  400n

def start() -> St:
  St{Idle{}, None{}}

def cell_le(a: Cell, b: Cell) -> Bool:
  match a:
    case Cell{+ar, ac}:
      match b:
        case Cell{+br, bc}:
          Bool.or(Nat.is_lt(ar, br), Bool.and(Nat.is_eq(ar, br), Nat.is_le(ac, bc)))

def cell_eq(a: Cell, b: Cell) -> Bool:
  match a:
    case Cell{ar, ac}:
      match b:
        case Cell{br, bc}:
          Bool.and(Nat.is_eq(ar, br), Nat.is_eq(ac, bc))

def order(+a: Cell, +b: Cell) -> Rng:
  Bool.pick(Rng, cell_le(a, b), Rng{a, b}, Rng{b, a})

def glast(g: Nat, +c: Nat) -> Nat:
  match g:
    case 0n:
      c
    case 1n+p:
      Nat.add(p, c)

def gnext(g: Nat, c: Nat) -> Nat:
  1n+glast(g, c)

def width(gs: List<&2, Nat>, c: Nat) -> Nat:
  match gs:
    case Nil{}:
      c
    case Con{g, rest}:
      width(rest, gnext(g, c))

def sel(m: Mode) -> Maybe<&2, Rng>:
  match m:
    case Idle{}:
      None{}
    case Pressed{a}:
      None{}
    case Selecting{a, h}:
      Some{order(a, h)}
    case Picked{r}:
      Some{r}
    case Shown{r}:
      Some{r}

def seen(m: Mode) -> Bool:
  match m:
    case Idle{}:
      False{}
    case Pressed{a}:
      False{}
    case Selecting{a, h}:
      True{}
    case Picked{r}:
      True{}
    case Shown{r}:
      True{}

def quiet(+m: Mode, last: Maybe<&2, Click>) -> Res:
  Res{St{m, last}, Out{sel(m), None{}, PanNone{}, False{}}}

def cleared(eat: Bool) -> Res:
  Res{St{Idle{}, None{}}, Out{None{}, None{}, PanNone{}, eat}}

def next(n: Nat) -> Nat:
  match n:
    case 0n:
      1n
    case 1n+p:
      match p:
        case 0n:
          2n
        case 1n+q:
          match q:
            case 0n:
              3n
            case 1n+x:
              1n

def near(on: Bool, n: Nat) -> Nat:
  match on:
    case True{}:
      next(n)
    case False{}:
      1n

def clicks(last: Maybe<&2, Click>, +at: Cell, +time: Nat) -> Nat:
  match last:
    case None{}:
      1n
    case Some{k}:
      match k:
        case Click{a, +t, n}:
          near(Bool.and(cell_eq(a, at), Bool.and(Nat.is_le(t, time), Nat.is_le(Nat.sub(time, t), window()))), n)

def word.last(gs: List<&2, Nat>, +e: Nat) -> Nat:
  match gs:
    case Nil{}:
      e
    case Con{g, rest}:
      match g:
        case 0n:
          e
        case 1n+p:
          word.last(rest, Nat.add(p, 1n+e))

def word.blank(hit: Bool, more: Maybe<&2, Rng>) -> Maybe<&2, Rng>:
  match hit:
    case True{}:
      None{}
    case False{}:
      more

def word.glyph(hit: Bool, +r: Nat, s: Nat, rest: List<&2, Nat>, e: Nat, more: Maybe<&2, Rng>) -> Maybe<&2, Rng>:
  match hit:
    case True{}:
      Some{Rng{Cell{r, s}, Cell{r, word.last(rest, e)}}}
    case False{}:
      more

def word(gs: List<&2, Nat>, +c: Nat, +s: Nat, +x: Nat, +r: Nat) -> Maybe<&2, Rng>:
  match gs:
    case Nil{}:
      None{}
    case Con{g, +rest}:
      match g:
        case 0n:
          word.blank(Nat.is_le(x, c), word(rest, 1n+c, 1n+c, x, r))
        case 1n+p:
          +e = Nat.add(p, c)
          word.glyph(Nat.is_le(x, e), r, s, rest, e, word(rest, 1n+e, s, x, r))

def picked_or(m: Maybe<&2, Rng>, at: Cell) -> Mode:
  match m:
    case None{}:
      Pressed{at}
    case Some{r}:
      Picked{r}

def line.of(w: Nat, +r: Nat, x: Nat) -> Mode:
  match w:
    case 0n:
      Pressed{Cell{r, x}}
    case 1n+p:
      Picked{Rng{Cell{r, 0n}, Cell{r, p}}}

def press.pick(q: Nat, +r: Nat, +x: Nat, gs: List<&2, Nat>) -> Mode:
  match q:
    case 0n:
      picked_or(word(gs, 0n, 0n, x, r), Cell{r, x})
    case 1n+y:
      line.of(width(gs, 0n), r, x)

def press.cell(q: Nat, at: Cell, gs: List<&2, Nat>) -> Mode:
  match at:
    case Cell{r, x}:
      press.pick(q, r, x, gs)

def press.mode(n: Nat, at: Cell, gs: List<&2, Nat>) -> Mode:
  match n:
    case 0n:
      Pressed{at}
    case 1n+p:
      match p:
        case 0n:
          Pressed{at}
        case 1n+q:
          press.cell(q, at, gs)

def press.go(+m: Mode, k: Click) -> Res:
  Res{St{m, Some{k}}, Out{sel(m), None{}, PanNone{}, False{}}}

def press(last: Maybe<&2, Click>, +at: Cell, +time: Nat, gs: List<&2, Nat>) -> Res:
  +n = clicks(last, at, time)
  press.go(press.mode(n, at, gs), Click{at, time, n})

def clamp(at: Cell, +lo: Nat, +hi: Nat) -> Cell:
  match at:
    case Cell{+r, c}:
      Cell{Bool.pick(Nat, Nat.is_lt(r, lo), lo, Bool.pick(Nat, Nat.is_lt(hi, r), hi, r)), c}

def pan(at: Cell, +lo: Nat, +hi: Nat) -> Pan:
  match at:
    case Cell{+r, c}:
      Bool.pick(Pan, Nat.is_lt(r, lo), PanUp{}, Bool.pick(Pan, Nat.is_lt(hi, r), PanDown{}, PanNone{}))

def moved(+m: Mode, p: Pan) -> Res:
  Res{St{m, None{}}, Out{sel(m), None{}, p, False{}}}

def drag.picked(r: Rng, +h: Cell, p: Pan) -> Res:
  match r:
    case Rng{+s, +e}:
      moved(Selecting{Bool.pick(Cell, cell_le(s, h), s, e), h}, p)

def drag(m: Mode, +at: Cell, +lo: Nat, +hi: Nat) -> Res:
  match m:
    case Idle{}:
      quiet(Idle{}, None{})
    case Pressed{+a}:
      +h = clamp(at, lo, hi)
      Bool.pick(Res, cell_eq(a, h), moved(Pressed{a}, pan(at, lo, hi)), moved(Selecting{a, h}, pan(at, lo, hi)))
    case Selecting{a, h}:
      moved(Selecting{a, clamp(at, lo, hi)}, pan(at, lo, hi))
    case Picked{r}:
      drag.picked(r, clamp(at, lo, hi), pan(at, lo, hi))
    case Shown{r}:
      quiet(Shown{r}, None{})

def before(+c: Nat, to: Maybe<&2, Nat>) -> Bool:
  match to:
    case None{}:
      True{}
    case Some{t}:
      Nat.is_le(c, t)

def reach(from: Maybe<&2, Nat>, g: Nat, +c: Nat) -> Bool:
  match from:
    case None{}:
      True{}
    case Some{f}:
      Nat.is_le(f, glast(g, c))

def lo.pick(reach: Bool, j: Nat, more: Nat) -> Nat:
  match reach:
    case True{}:
      j
    case False{}:
      more

def row_lo(gs: List<&2, Nat>, +c: Nat, +j: Nat, +from: Maybe<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      j
    case Con{+g, rest}:
      lo.pick(reach(from, g, c), j, row_lo(rest, gnext(g, c), 1n+j, from))

def counts(trim: Bool, g: Nat) -> Bool:
  match trim:
    case False{}:
      True{}
    case True{}:
      match g:
        case 0n:
          False{}
        case 1n+p:
          True{}

def nb.pick(more: Nat, here: Bool, j: Nat) -> Nat:
  match more:
    case 0n:
      match here:
        case True{}:
          1n+j
        case False{}:
          0n
    case 1n+p:
      1n+p

def row_nb(gs: List<&2, Nat>, +c: Nat, +j: Nat, +to: Maybe<&2, Nat>, +trim: Bool) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{+g, rest}:
      nb.pick(row_nb(rest, gnext(g, c), 1n+j, to, trim), Bool.and(before(c, to), counts(trim, g)), j)

def max.pick(le: Bool, a: Nat, b: Nat) -> Nat:
  match le:
    case True{}:
      b
    case False{}:
      a

def not_cont(w: Wrap) -> Bool:
  match w:
    case Single{}:
      True{}
    case Head{}:
      True{}
    case Cont{}:
      False{}

def blank_to(gs: List<&2, Nat>, +to: Maybe<&2, Nat>) -> Bool:
  Nat.is_eq(row_nb(gs, 0n, 0n, to, True{}), 0n)

def rest_blank(rows: List<&2, Row>, k: Nat, +c2: Nat) -> Bool:
  match rows:
    case Nil{}:
      True{}
    case Con{row, more}:
      match row:
        case Row{w, gs}:
          match k:
            case 0n:
              Bool.or(not_cont(w), blank_to(gs, Some{c2}))
            case 1n+m:
              Bool.or(not_cont(w), Bool.and(blank_to(gs, None{}), rest_blank(more, m, c2)))

def piece(row: Row, i: Nat, +from: Maybe<&2, Nat>, +to: Maybe<&2, Nat>, +trim: Bool, first: Bool) -> Piece:
  match row:
    case Row{w, +gs}:
      +lo = row_lo(gs, 0n, 0n, from)
      +nb = row_nb(gs, 0n, 0n, to, trim)
      Piece{i, lo, max.pick(Nat.is_le(lo, nb), lo, nb), Bool.and(Bool.not(first), not_cont(w))}

def copy.go(rows: List<&2, Row>, +i: Nat, k: Nat, from: Maybe<&2, Nat>, +c2: Nat, first: Bool) -> List<&2, Piece>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{row, +rest}:
      match k:
        case 0n:
          [piece(row, i, from, Some{c2}, True{}, first)]
        case 1n++m:
          piece(row, i, from, None{}, rest_blank(rest, m, c2), first) <> copy.go(rest, 1n+i, m, None{}, c2, False{})

def copy.rows(below: Bool, rows: List<&2, Row>, k: Nat, c1: Nat, c2: Nat) -> List<&2, Piece>:
  match below:
    case True{}:
      Nil{}
    case False{}:
      copy.go(rows, 0n, k, Some{c1}, c2, True{})

def copy(r: Rng, rows: List<&2, Row>) -> List<&2, Piece>:
  match r:
    case Rng{s, e}:
      match s:
        case Cell{+r1, c1}:
          match e:
            case Cell{+r2, c2}:
              copy.rows(Nat.is_lt(r2, r1), rows, Nat.sub(r2, r1), c1, c2)

def copied(+r: Rng, last: Maybe<&2, Click>, rows: List<&2, Row>) -> Res:
  Res{St{Shown{r}, last}, Out{Some{r}, Some{copy(r, rows)}, PanNone{}, False{}}}

def release(m: Mode, last: Maybe<&2, Click>, rows: List<&2, Row>) -> Res:
  match m:
    case Idle{}:
      quiet(Idle{}, last)
    case Pressed{a}:
      quiet(Idle{}, last)
    case Selecting{a, h}:
      copied(order(a, h), last, rows)
    case Picked{r}:
      copied(r, last, rows)
    case Shown{r}:
      quiet(Shown{r}, last)

def step(s: St, e: Ev) -> Res:
  match s:
    case St{m, last}:
      match e:
        case EvPress{at, time, gs}:
          press(last, at, time, gs)
        case EvDrag{at, lo, hi}:
          drag(m, at, lo, hi)
        case EvRelease{rows}:
          release(m, last, rows)
        case EvKey{}:
          cleared(False{})
        case EvEsc{}:
          cleared(seen(m))
        case EvWheel{}:
          cleared(False{})
        case EvChanged{}:
          cleared(False{})
