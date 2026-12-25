import Base

type Msg is Data:
  Msg{session: Nat, body: Nat}

type Span is Data:
  Span{start: Nat, count: Nat}

type Item is Data:
  Line{start: Nat, covers: List<&2, Msg>}
  Turn{msg: Msg}

type Pin is Data:
  Pin{head: Nat, view: List<&2, Span>}

def log.keep(b: Bool, m: Msg, rest: List<&2, Msg>) -> List<&2, Msg>:
  match b:
    case True{}:
      m <> rest
    case False{}:
      rest

def log.one(+s: Nat, m: Msg, rest: List<&2, Msg>) -> List<&2, Msg>:
  match m:
    case Msg{+who, body}:
      log.keep(Nat.is_eq(who, s), Msg{who, body}, rest)

def log(+s: Nat, evs: List<&2, Msg>) -> List<&2, Msg>:
  match evs:
    case Nil{}:
      Nil{}
    case m <> t:
      log.one(s, m, log(s, t))

def Span.start(sp: Span) -> Nat:
  match sp:
    case Span{st, c}:
      st

def starts(view: List<&2, Span>) -> List<&2, Nat>:
  match view:
    case Nil{}:
      Nil{}
    case sp <> t:
      Span.start(sp) <> starts(t)

def history_lines.step(b: Bool, n: Nat) -> Nat:
  match b:
    case True{}:
      1n+n
    case False{}:
      0n

def history_lines.go(xs: List<&2, Nat>, +end: Nat) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      history_lines.step(Nat.is_lt(x, end), history_lines.go(t, end))

def history_lines(through: Nat, verbatim: Nat, starts: List<&2, Nat>) -> Nat:
  history_lines.go(starts, Nat.sub(through, verbatim))

def line(+lg: List<&2, Msg>, sp: Span) -> Item:
  match sp:
    case Span{+st, c}:
      Line{st, List.take(&2, Msg, List.drop(&2, Msg, lg, st), c)}

def lines(+lg: List<&2, Msg>, view: List<&2, Span>) -> List<&2, Item>:
  match view:
    case Nil{}:
      Nil{}
    case sp <> t:
      line(lg, sp) <> lines(lg, t)

def turns(ms: List<&2, Msg>) -> List<&2, Item>:
  match ms:
    case Nil{}:
      Nil{}
    case m <> t:
      Turn{m} <> turns(t)

def request(+s: Nat, evs: List<&2, Msg>, +view: List<&2, Span>, +window: Nat) -> List<&2, Item>:
  +lg = log(s, evs)
  +total = List.length(&2, Msg, lg)
  +kept = List.take(&2, Span, view, history_lines(total, window, starts(view)))
  List.append(&2, Item, lines(lg, kept), turns(List.drop(&2, Msg, lg, Nat.sub(total, window))))

def pin.keep(b: Bool, p: Pin, +head: Nat, fresh: List<&2, Span>) -> Pin:
  match b:
    case True{}:
      p
    case False{}:
      Pin{head, fresh}

def pin(p: Pin, +head: Nat, fresh: List<&2, Span>) -> Pin:
  match p:
    case Pin{+h, v}:
      pin.keep(Nat.is_eq(h, head), Pin{h, v}, head, fresh)
