import Base

type St is Data:
  Active{}
  Final{}
  Comm{}

type Blk is Data:
  Blk{id: Nat, st: St, len: Nat}

type Ev is Data:
  Open{}
  Grow{id: Nat, n: Nat}
  Fin{id: Nat}
  Flush{}
  Resize{w: Nat}

type Tx is Data:
  Tx{blocks: List<&2, Blk>, next: Nat, width: Nat}

def Tx.blocks(t: Tx) -> List<&2, Blk>:
  match t:
    case Tx{b, n, w}:
      b

def Blk.id(b: Blk) -> Nat:
  match b:
    case Blk{i, s, l}:
      i

def bid.at(+bs: List<&2, Blk>, +x: Nat) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case b <> rest:
      Nat.is_eq(Blk.id(b), x)

def grow1(b: Blk, +n: Nat) -> Blk:
  match b:
    case Blk{i, s, +l}:
      match s:
        case Active{}:
          Blk{i, Active{}, Nat.max(l, Nat.min(Nat.add(l, n), 4294967295n))}
        case Final{}:
          Blk{i, Final{}, l}
        case Comm{}:
          Blk{i, Comm{}, l}

def fin1(b: Blk) -> Blk:
  match b:
    case Blk{i, s, l}:
      match s:
        case Active{}:
          Blk{i, Final{}, l}
        case Final{}:
          Blk{i, Final{}, l}
        case Comm{}:
          Blk{i, Comm{}, l}

def edit.one(b: Blk, g: Maybe<&2, Nat>) -> Blk:
  match g:
    case None{}:
      fin1(b)
    case Some{n}:
      grow1(b, n)

def edit.go(bs: List<&2, Blk>, +x: Nat, +g: Maybe<&2, Nat>, hit: Bool) -> List<&2, Blk>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> +rest:
      match hit:
        case True{}:
          edit.one(b, g) <> edit.go(rest, x, g, bid.at(rest, x))
        case False{}:
          b <> edit.go(rest, x, g, bid.at(rest, x))

def edit(+bs: List<&2, Blk>, +x: Nat, +g: Maybe<&2, Nat>) -> List<&2, Blk>:
  edit.go(bs, x, g, bid.at(bs, x))

def flush(bs: List<&2, Blk>) -> List<&2, Blk>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case Blk{i, s, l}:
          match s:
            case Comm{}:
              Blk{i, Comm{}, l} <> flush(rest)
            case Final{}:
              Blk{i, Comm{}, l} <> flush(rest)
            case Active{}:
              Blk{i, Active{}, l} <> rest

def step(t: Tx, e: Ev) -> Tx:
  match t:
    case Tx{bs, +n, w}:
      match e:
        case Open{}:
          Tx{List.append(&2, Blk, bs, [Blk{n, Active{}, 0n}]), 1n+n, w}
        case Grow{x, k}:
          Tx{edit(bs, x, Some{k}), n, w}
        case Fin{x}:
          Tx{edit(bs, x, None{}), n, w}
        case Flush{}:
          Tx{flush(bs), n, w}
        case Resize{v}:
          Tx{bs, n, v}

def run(es: List<&2, Ev>, t: Tx) -> Tx:
  match es:
    case Nil{}:
      t
    case e <> rest:
      run(rest, step(t, e))

type Line is Data:
  Line{id: Nat, len: Nat}

def scroll(bs: List<&2, Blk>) -> List<&2, Line>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case Blk{i, s, l}:
          match s:
            case Comm{}:
              Line{i, l} <> scroll(rest)
            case Final{}:
              Nil{}
            case Active{}:
              Nil{}

def gapless.go(bs: List<&2, Blk>, +seen: Bool) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> rest:
      match b:
        case Blk{i, s, l}:
          match s:
            case Comm{}:
              Bool.and(Bool.not(seen), gapless.go(rest, seen))
            case Final{}:
              gapless.go(rest, True{})
            case Active{}:
              gapless.go(rest, True{})

def gapless(bs: List<&2, Blk>) -> Bool:
  gapless.go(bs, False{})

def flushed(bs: List<&2, Blk>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> rest:
      match b:
        case Blk{i, s, l}:
          match s:
            case Comm{}:
              flushed(rest)
            case Final{}:
              False{}
            case Active{}:
              True{}

def pre(xs: List<&2, Line>, ys: List<&2, Line>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Line{a, b} <> xr:
      match ys:
        case Nil{}:
          False{}
        case Line{c, d} <> yr:
          Bool.and(Bool.and(Nat.is_eq(a, c), Nat.is_eq(b, d)), pre(xr, yr))

type PEv is Data:
  Chunk{n: Nat}
  Frame{}

type Pace is Data:
  Pace{recv: Nat, shown: Nat}

def Pace.recv(p: Pace) -> Nat:
  match p:
    case Pace{r, s}:
      r

def Pace.shown(p: Pace) -> Nat:
  match p:
    case Pace{r, s}:
      s

def share.at(below: Bool, +k: Nat, +b: Nat) -> Nat:
  match below:
    case True{}:
      Nat.div(b, 1n+k)
    case False{}:
      0n

def share(+k: Nat, +b: Nat) -> Nat:
  share.at(Nat.is_lt(k, b), k, b)

def reveal(+min: Nat, +k: Nat, +b: Nat) -> Nat:
  Nat.min(b, Nat.max(min, share(k, b)))

def pace.step(+min: Nat, +k: Nat, p: Pace, e: PEv) -> Pace:
  match p:
    case Pace{+r, +s}:
      match e:
        case Chunk{n}:
          Pace{Nat.add(r, n), s}
        case Frame{}:
          Pace{r, Nat.add(s, reveal(min, k, Nat.sub(r, s)))}

def pace.run(es: List<&2, PEv>, +min: Nat, +k: Nat, p: Pace) -> Pace:
  match es:
    case Nil{}:
      p
    case e <> rest:
      pace.run(rest, min, k, pace.step(min, k, p, e))

def frames(n: Nat) -> List<&2, PEv>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      Frame{} <> frames(m)

type Shown is Data:
  Drawn{frame: Nat, full: Bool}
  Error{frame: Nat}

def present(f: Nat, g: Nat, ok1: Bool, ok2: Bool) -> Shown:
  match ok1:
    case True{}:
      Drawn{f, False{}}
    case False{}:
      match ok2:
        case True{}:
          Drawn{g, True{}}
        case False{}:
          Error{f}

def checked(s: Shown, ok1: Bool, ok2: Bool) -> Bool:
  match s:
    case Drawn{f, full}:
      match full:
        case False{}:
          ok1
        case True{}:
          ok2
    case Error{f}:
      Bool.not(Bool.or(ok1, ok2))

type Paint is Data:
  Put{frame: Nat, full: Bool}
  Fresh{frame: Nat}
  Kept{frame: Nat}

def resync(s: Shown, h: Nat, ok3: Bool) -> Paint:
  match s:
    case Drawn{f, full}:
      Put{f, full}
    case Error{f}:
      match ok3:
        case True{}:
          Fresh{h}
        case False{}:
          Kept{f}

type Rect is Data:
  Rect{y: Nat, h: Nat}

def vstack(hs: List<&2, Nat>, +y: Nat, +rows: Nat) -> List<&2, Rect>:
  match hs:
    case Nil{}:
      Nil{}
    case +h <> rest:
      Rect{y, Nat.min(h, Nat.sub(rows, y))} <> vstack(rest, Nat.add(y, h), rows)

def inside(rs: List<&2, Rect>, +rows: Nat) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> rest:
      match r:
        case Rect{y, +h}:
          Bool.and(Bool.or(Nat.is_eq(h, 0n), Nat.is_le(Nat.add(y, h), rows)), inside(rest, rows))

def apart(rs: List<&2, Rect>, +y: Nat) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> rest:
      match r:
        case Rect{+ry, rh}:
          Bool.and(Nat.is_le(y, ry), apart(rest, Nat.add(ry, rh)))

def heights(rs: List<&2, Rect>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Rect{y, h}:
          h <> heights(rest)

def sum(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      Nat.add(x, sum(rest))
