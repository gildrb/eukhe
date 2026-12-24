import Base
import ../../bend/thread.bend as Th

def mine(+s: Nat, m: Th.Msg) -> Bool:
  match m:
    case Th.Msg{who, body}:
      Nat.is_eq(who, s)

def only(b: Bool, m: Th.Msg) -> List<&2, Th.Msg>:
  match b:
    case True{}:
      [m]
    case False{}:
      []

def chat(+s: Nat, evs: List<&2, Th.Msg>) -> List<&2, Th.Msg>:
  match evs:
    case Nil{}:
      Nil{}
    case +m <> t:
      List.append(&2, Th.Msg, only(mine(s, m), m), chat(s, t))

def own(+s: Nat, ms: List<&2, Th.Msg>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      Bool.and(mine(s, m), own(s, t))

def item_own(+s: Nat, it: Th.Item) -> Bool:
  match it:
    case Th.Line{st, ms}:
      own(s, ms)
    case Th.Turn{m}:
      mine(s, m)

def items_own(+s: Nat, its: List<&2, Th.Item>) -> Bool:
  match its:
    case Nil{}:
      True{}
    case it <> t:
      Bool.and(item_own(s, it), items_own(s, t))

def turns(ms: List<&2, Th.Msg>) -> List<&2, Th.Item>:
  match ms:
    case Nil{}:
      Nil{}
    case m <> t:
      Th.Turn{m} <> turns(t)

def is_line(it: Th.Item) -> Bool:
  match it:
    case Th.Line{st, ms}:
      True{}
    case Th.Turn{m}:
      False{}

def no_turns(its: List<&2, Th.Item>) -> Bool:
  match its:
    case Nil{}:
      True{}
    case it <> t:
      Bool.and(is_line(it), no_turns(t))

def end(+ch: List<&2, Th.Msg>, window: Nat) -> Nat:
  Nat.sub(List.length(&2, Th.Msg, ch), window)

def item_before(+e: Nat, it: Th.Item) -> Bool:
  match it:
    case Th.Line{st, ms}:
      Nat.is_lt(st, e)
    case Th.Turn{m}:
      True{}

def lines_before(+e: Nat, its: List<&2, Th.Item>) -> Bool:
  match its:
    case Nil{}:
      True{}
    case it <> t:
      Bool.and(item_before(e, it), lines_before(e, t))

def item_start(it: Th.Item) -> List<&2, Nat>:
  match it:
    case Th.Line{st, ms}:
      [st]
    case Th.Turn{m}:
      []

def line_starts(its: List<&2, Th.Item>) -> List<&2, Nat>:
  match its:
    case Nil{}:
      Nil{}
    case it <> t:
      List.append(&2, Nat, item_start(it), line_starts(t))

def view_starts(view: List<&2, Th.Span>) -> List<&2, Nat>:
  match view:
    case Nil{}:
      Nil{}
    case sp <> t:
      match sp:
        case Th.Span{st, c}:
          st <> view_starts(t)

def below(b: Bool, x: Nat) -> List<&2, Nat>:
  match b:
    case True{}:
      [x]
    case False{}:
      []

def before(+e: Nat, xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> t:
      List.append(&2, Nat, below(Nat.is_lt(x, e), x), before(e, t))

def ascending.go(xs: List<&2, Nat>, +prev: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> t:
      Bool.and(Nat.is_le(prev, x), ascending.go(t, x))

def ascending(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> t:
      ascending.go(t, x)

def all_below(+e: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(Nat.is_lt(x, e), all_below(e, t))

def opens_at_or_past(e: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Nat.is_le(e, x)

def leading(+e: Nat, +xs: List<&2, Nat>, +n: Nat) -> Bool:
  Bool.and(Nat.is_le(n, List.length(&2, Nat, xs)), Bool.and(all_below(e, List.take(&2, Nat, xs, n)), opens_at_or_past(e, List.drop(&2, Nat, xs, n))))

def msg_eq(a: Th.Msg, b: Th.Msg) -> Bool:
  match a:
    case Th.Msg{s1, b1}:
      match b:
        case Th.Msg{s2, b2}:
          Bool.and(Nat.is_eq(s1, s2), Nat.is_eq(b1, b2))

def is_prefix(ms: List<&2, Th.Msg>, d: List<&2, Th.Msg>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> mt:
      match d:
        case Nil{}:
          False{}
        case x <> dt:
          Bool.and(msg_eq(m, x), is_prefix(mt, dt))

def covers(+ms: List<&2, Th.Msg>, +d: List<&2, Th.Msg>, +c: Nat) -> Bool:
  Bool.and(is_prefix(ms, d), Nat.is_eq(List.length(&2, Th.Msg, ms), Nat.min(c, List.length(&2, Th.Msg, d))))

def span_start(sp: Th.Span) -> Nat:
  match sp:
    case Th.Span{st, c}:
      st

def line_ok(+ch: List<&2, Th.Msg>, sp: Th.Span, it: Th.Item) -> Bool:
  match sp:
    case Th.Span{+st, c}:
      match it:
        case Th.Line{st2, ms}:
          Bool.and(Nat.is_eq(st2, st), covers(ms, List.drop(&2, Th.Msg, ch, st), c))
        case Th.Turn{m}:
          False{}

def is_turn(it: Th.Item) -> Bool:
  match it:
    case Th.Line{st, ms}:
      False{}
    case Th.Turn{m}:
      True{}

def no_lines(its: List<&2, Th.Item>) -> Bool:
  match its:
    case Nil{}:
      True{}
    case it <> t:
      Bool.and(is_turn(it), no_lines(t))

def sel(b: Bool, x: Bool, y: Bool) -> Bool:
  match b:
    case True{}:
      x
    case False{}:
      y

def lines_match(view: List<&2, Th.Span>, +ch: List<&2, Th.Msg>, +e: Nat, its: List<&2, Th.Item>) -> Bool:
  match view:
    case Nil{}:
      no_lines(its)
    case +sp <> vt:
      match its:
        case Nil{}:
          Nat.is_le(e, span_start(sp))
        case +it <> +rest:
          sel(Nat.is_lt(span_start(sp), e), Bool.and(line_ok(ch, sp, it), lines_match(vt, ch, e, rest)), no_lines(it <> rest))
