import Base

type B is Data:
  A{}
  R{}
  N{}

type End is Data:
  Lf{}
  CrLf{}

type Lines is Data:
  More{text: List<&2, B>, end: End, rest: Lines}
  Last{text: List<&2, B>}

type Piece is Data:
  Piece{text: List<&2, B>, end: Maybe<&2, End>}

type Doc is Data:
  Doc{bom: Bool, body: List<&2, B>}

type Ed is Data:
  Ed{bom: Bool, first: End, pieces: List<&2, Piece>}

def ebytes(e: End) -> List<&2, B>:
  match e:
    case Lf{}:
      [N{}]
    case CrLf{}:
      [R{}, N{}]

def push(b: B, ls: Lines) -> Lines:
  match ls:
    case More{t, e, r}:
      More{b <> t, e, r}
    case Last{t}:
      Last{b <> t}

def cons(b: B, ls: Lines) -> Lines:
  match b:
    case A{}:
      push(A{}, ls)
    case N{}:
      More{[], Lf{}, ls}
    case R{}:
      match ls:
        case More{t, e, r}:
          match t:
            case Nil{}:
              match e:
                case Lf{}:
                  More{[], CrLf{}, r}
                case CrLf{}:
                  More{[R{}], CrLf{}, r}
            case h <> tt:
              More{R{} <> (h <> tt), e, r}
        case Last{t}:
          Last{R{} <> t}

def split(bs: List<&2, B>) -> Lines:
  match bs:
    case Nil{}:
      Last{[]}
    case b <> rest:
      cons(b, split(rest))

def pieces(ls: Lines) -> List<&2, Piece>:
  match ls:
    case More{t, e, r}:
      Piece{t, Some{e}} <> pieces(r)
    case Last{t}:
      [Piece{t, None{}}]

def first(ls: Lines) -> End:
  match ls:
    case More{t, e, r}:
      e
    case Last{t}:
      Lf{}

def load(f: Doc) -> Ed:
  match f:
    case Doc{bom, +bs}:
      Ed{bom, first(split(bs)), pieces(split(bs))}

def fresh(xs: List<&2, List<&2, B>>) -> List<&2, Piece>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      Piece{x, None{}} <> fresh(rest)

def edit(d: Ed, +s: Nat, k: Nat, xs: List<&2, List<&2, B>>) -> Ed:
  match d:
    case Ed{bom, c, +ps}:
      Ed{bom, c, List.append(&2, Piece, List.take(&2, Piece, ps, s), List.append(&2, Piece, fresh(xs), List.drop(&2, Piece, ps, Nat.add(s, k))))}

def sep(en: Maybe<&2, End>, c: End) -> End:
  match en:
    case None{}:
      c
    case Some{e}:
      e

def emit(rest: List<&2, Piece>, c: End, p: Piece) -> List<&2, B>:
  match rest:
    case Nil{}:
      match p:
        case Piece{t, en}:
          t
    case q <> more:
      match p:
        case Piece{t, en}:
          +s = sep(en, c)
          List.append(&2, B, t, List.append(&2, B, ebytes(s), emit(more, s, q)))

def start(ps: List<&2, Piece>, c: End) -> List<&2, B>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      emit(rest, c, p)

def persist(d: Ed) -> Doc:
  match d:
    case Ed{bom, c, ps}:
      Doc{bom, start(ps, c)}

type Run is Data:
  Run{end: Maybe<&2, End>, n: Nat}

type Seps is Data:
  Seps{end: End, n: Nat}

def plan(rs: List<&2, Run>, c: End) -> List<&2, Seps>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Run{o, n}:
          match n:
            case 0n:
              plan(rest, c)
            case 1n+m:
              +s = sep(o, c)
              Seps{s, 1n+m} <> plan(rest, s)

def isN(b: B) -> Bool:
  match b:
    case A{}:
      False{}
    case R{}:
      False{}
    case N{}:
      True{}

def lfs(bs: List<&2, B>) -> Nat:
  match bs:
    case Nil{}:
      0n
    case b <> rest:
      match b:
        case A{}:
          lfs(rest)
        case R{}:
          lfs(rest)
        case N{}:
          1n+lfs(rest)

def upto(bs: List<&2, B>, n: Nat) -> List<&2, B>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case A{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              A{} <> upto(rest, 1n+m)
        case R{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              R{} <> upto(rest, 1n+m)
        case N{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              N{} <> upto(rest, m)

def from(bs: List<&2, B>, n: Nat) -> List<&2, B>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case A{}:
          match n:
            case 0n:
              A{} <> rest
            case 1n+m:
              from(rest, 1n+m)
        case R{}:
          match n:
            case 0n:
              R{} <> rest
            case 1n+m:
              from(rest, 1n+m)
        case N{}:
          match n:
            case 0n:
              N{} <> rest
            case 1n+m:
              from(rest, m)

def lead(p: Bool, xs: List<&2, B>) -> List<&2, B>:
  match p:
    case True{}:
      R{} <> xs
    case False{}:
      xs

def nm(bs: List<&2, B>, p: Bool) -> List<&2, B>:
  match bs:
    case Nil{}:
      lead(p, Nil{})
    case b <> rest:
      match b:
        case A{}:
          lead(p, A{} <> nm(rest, False{}))
        case R{}:
          lead(p, nm(rest, True{}))
        case N{}:
          N{} <> nm(rest, False{})

def norm(bs: List<&2, B>) -> List<&2, B>:
  nm(bs, False{})

def pushN(b: B, ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match ps:
    case Nil{}:
      [[b]]
    case q <> m:
      (b <> q) <> m

def step(b: B, ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match b:
    case A{}:
      pushN(A{}, ps)
    case R{}:
      pushN(R{}, ps)
    case N{}:
      Nil{} <> ps

def splitN(bs: List<&2, B>) -> List<&2, List<&2, B>>:
  match bs:
    case Nil{}:
      [[]]
    case b <> rest:
      step(b, splitN(rest))

def endsN.go(rest: List<&2, B>, b: B) -> Bool:
  match rest:
    case Nil{}:
      isN(b)
    case c <> more:
      endsN.go(more, c)

def endsN(bs: List<&2, B>) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case b <> rest:
      endsN.go(rest, b)

def init.go(m: List<&2, List<&2, B>>, p: List<&2, B>) -> List<&2, List<&2, B>>:
  match m:
    case Nil{}:
      Nil{}
    case q <> more:
      p <> init.go(more, q)

def init(ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> m:
      init.go(m, p)

def fin(e: Bool, ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match e:
    case True{}:
      init(ps)
    case False{}:
      ps

def read_rows(bs: List<&2, B>) -> List<&2, List<&2, B>>:
  +ys = norm(bs)
  fin(endsN(ys), splitN(ys))

def stripR.go(rest: List<&2, B>, b: B) -> List<&2, B>:
  match rest:
    case Nil{}:
      match b:
        case A{}:
          [A{}]
        case R{}:
          Nil{}
        case N{}:
          [N{}]
    case c <> more:
      b <> stripR.go(more, c)

def stripR(xs: List<&2, B>) -> List<&2, B>:
  match xs:
    case Nil{}:
      Nil{}
    case b <> rest:
      stripR.go(rest, b)

def lines.go(m: List<&2, List<&2, B>>, p: List<&2, B>) -> List<&2, List<&2, B>>:
  match m:
    case Nil{}:
      [p]
    case q <> more:
      stripR(p) <> lines.go(more, q)

def lines(ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> m:
      lines.go(m, p)

def lastrow.go(m: List<&2, List<&2, B>>, p: List<&2, B>) -> List<&2, List<&2, B>>:
  match m:
    case Nil{}:
      match p:
        case Nil{}:
          Nil{}
        case c <> cs:
          [c <> cs]
    case q <> more:
      p <> lastrow.go(more, q)

def lastrow(ps: List<&2, List<&2, B>>) -> List<&2, List<&2, B>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> m:
      lastrow.go(m, p)

def grep_rows(bs: List<&2, B>) -> List<&2, List<&2, B>>:
  lastrow(lines(splitN(bs)))

type Line is Data:
  Line{len: Nat, end: Maybe<&2, End>}

type Proj is Data:
  Proj{bom: Bool, lines: List<&2, Line>}

def proj.line(p: Piece) -> Line:
  match p:
    case Piece{t, en}:
      Line{List.length(&2, B, t), en}

def proj.lines(ps: List<&2, Piece>) -> List<&2, Line>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      proj.line(p) <> proj.lines(rest)

def proj(f: Doc) -> Proj:
  match f:
    case Doc{bom, bs}:
      Proj{bom, proj.lines(pieces(split(bs)))}

def first_end(ls: List<&2, Line>) -> Maybe<&2, End>:
  match ls:
    case Nil{}:
      None{}
    case l <> rest:
      match l:
        case Line{n, en}:
          match en:
            case None{}:
              first_end(rest)
            case Some{e}:
              Some{e}

def or_lf(m: Maybe<&2, End>) -> End:
  match m:
    case None{}:
      Lf{}
    case Some{e}:
      e

def carry(p: Proj) -> End:
  match p:
    case Proj{b, ls}:
      or_lf(first_end(ls))

def End.same(a: End, b: End) -> Bool:
  match a b:
    case Lf{} Lf{}:
      True{}
    case Lf{} CrLf{}:
      False{}
    case CrLf{} Lf{}:
      False{}
    case CrLf{} CrLf{}:
      True{}

type Kept is Data:
  Kept{bom: Bool, sep: End, warn: Bool}

def warn(k: Maybe<&2, End>, a: Maybe<&2, End>) -> Bool:
  match k:
    case None{}:
      False{}
    case Some{e}:
      match a:
        case None{}:
          False{}
        case Some{f}:
          Bool.not(End.same(e, f))

def write(prev: Proj, next: Proj) -> Kept:
  match prev next:
    case Proj{b, ls} Proj{c, ms}:
      +k = first_end(ls)
      Kept{b, or_lf(k), warn(k, first_end(ms))}
