import Base
import ../../bend/task_life.bend as Tl
import ../../bend/submission.bend as Sb

def rank(s: Tl.St) -> Nat:
  match s:
    case Tl.Pending{c}:
      0n
    case Tl.Running{c}:
      1n
    case Tl.Waiting{c, p}:
      1n
    case Tl.Completing{o}:
      2n
    case Tl.Terminal{o}:
      3n

def back_ok.to(c: Nat, t: Tl.St) -> Bool:
  match t:
    case Tl.Pending{d}:
      Nat.is_eq(c, d)
    case Tl.Running{d}:
      False{}
    case Tl.Waiting{d, p}:
      False{}
    case Tl.Completing{o}:
      False{}
    case Tl.Terminal{o}:
      False{}

def back_ok(s: Tl.St, t: Tl.St) -> Bool:
  match s:
    case Tl.Running{c}:
      back_ok.to(c, t)
    case Tl.Pending{c}:
      False{}
    case Tl.Waiting{c, p}:
      False{}
    case Tl.Completing{o}:
      False{}
    case Tl.Terminal{o}:
      False{}

def forward_ok(+s: Tl.St, r: Result<&2, &2, Tl.Why, Tl.St>) -> Bool:
  match r:
    case Fail{y}:
      True{}
    case Done{+t}:
      Bool.or(Nat.is_le(rank(s), rank(t)), back_ok(s, t))

def st_cp(s: Tl.St) -> Maybe<&2, Nat>:
  match s:
    case Tl.Pending{c}:
      Some{c}
    case Tl.Running{c}:
      Some{c}
    case Tl.Waiting{c, p}:
      Some{c}
    case Tl.Completing{o}:
      None{}
    case Tl.Terminal{o}:
      None{}

def st_out(s: Tl.St) -> Maybe<&2, Tl.Outcome>:
  match s:
    case Tl.Pending{c}:
      None{}
    case Tl.Running{c}:
      None{}
    case Tl.Waiting{c, p}:
      None{}
    case Tl.Completing{o}:
      Some{o}
    case Tl.Terminal{o}:
      Some{o}

def is_running(s: Tl.St) -> Bool:
  match s:
    case Tl.Pending{c}:
      False{}
    case Tl.Running{c}:
      True{}
    case Tl.Waiting{c, p}:
      False{}
    case Tl.Completing{o}:
      False{}
    case Tl.Terminal{o}:
      False{}

def is_terminal(s: Tl.St) -> Bool:
  match s:
    case Tl.Terminal{o}:
      True{}
    case Tl.Pending{c}:
      False{}
    case Tl.Running{c}:
      False{}
    case Tl.Waiting{c, p}:
      False{}
    case Tl.Completing{o}:
      False{}

def outcome_after(r: Result<&2, &2, Tl.Why, Tl.St>, o: Tl.Outcome) -> Maybe<&2, Tl.Outcome>:
  match r:
    case Fail{y}:
      Some{o}
    case Done{t}:
      st_out(t)

def resumed(r: Tl.St & Bool) -> Tl.St:
  (s, b) = r
  s

def recheck(r: Tl.St & Bool) -> Bool:
  (s, b) = r
  b

def may_run(r: Bool & List<&2, Bool>) -> Bool:
  (ok, ms) = r
  ok

def marks(r: Bool & List<&2, Bool>) -> List<&2, Bool>:
  (ok, ms) = r
  ms

def count(xs: List<&2, Bool>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      match x:
        case True{}:
          1n+count(t)
        case False{}:
          count(t)

def at(xs: List<&2, Bool>, i: Nat) -> Bool:
  match xs i:
    case Nil{} _:
      False{}
    case x <> t 0n:
      x
    case x <> t 1n+p:
      at(t, p)

def mark_rank(m: Tl.Mark) -> Nat:
  match m:
    case Tl.Clear{}:
      0n
    case Tl.Restart{}:
      1n
    case Tl.Request{}:
      2n

def pick_mark(b: Bool, x: Tl.Mark, y: Tl.Mark) -> Tl.Mark:
  match b:
    case True{}:
      x
    case False{}:
      y

def merge_spec(+a: Tl.Mark, +b: Tl.Mark) -> Tl.Mark:
  pick_mark(Nat.is_lt(mark_rank(a), mark_rank(b)), b, a)

def res_ok(r: Tl.Res) -> Bool:
  match r:
    case Tl.RCompleted{}:
      True{}
    case Tl.RFailed{}:
      False{}
    case Tl.RAborted{}:
      False{}
    case Tl.ROrphaned{}:
      False{}
    case Tl.RFaulted{}:
      False{}

def bad_end(s: Tl.St) -> Bool:
  match s:
    case Tl.Completing{o}:
      match o:
        case Tl.Outcome{r, h}:
          Bool.not(res_ok(r))
    case Tl.Terminal{o}:
      match o:
        case Tl.Outcome{r, h}:
          Bool.not(res_ok(r))
    case Tl.Pending{c}:
      False{}
    case Tl.Running{c}:
      False{}
    case Tl.Waiting{c, p}:
      False{}

def own_marks(rs: List<&2, Tl.Row>) -> List<&2, Tl.Mark>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match r:
        case Tl.Row{l, b, m}:
          m <> own_marks(t)

def row_mark(r: Maybe<&2, Tl.Row>) -> Maybe<&2, Tl.Mark>:
  match r:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Tl.Row{l, b, m}:
          Some{m}

def row_hit(r: Tl.Row) -> Bool:
  match r:
    case Tl.Row{l, b, m}:
      Bool.and(l, Bool.not(b))

def hit_at(rs: List<&2, Tl.Row>, i: Nat) -> Bool:
  match rs i:
    case Nil{} _:
      False{}
    case r <> t 0n:
      row_hit(r)
    case r <> t 1n+p:
      hit_at(t, p)

type SubStatus is Data:
  SQueued{}
  SPlaced{}
  SDone{}
  SUnanswered{}

def sub_status(s: Sb.Sub) -> SubStatus:
  match s:
    case Sb.InQueued{}:
      SQueued{}
    case Sb.InPlaced{e}:
      SPlaced{}
    case Sb.InAnswered{e, a}:
      SDone{}
    case Sb.InDropped{m}:
      SUnanswered{}
    case Sb.WrQueued{}:
      SQueued{}
    case Sb.WrPlaced{e}:
      SDone{}
    case Sb.WrDropped{}:
      SUnanswered{}

def status_rank(x: SubStatus) -> Nat:
  match x:
    case SQueued{}:
      0n
    case SPlaced{}:
      1n
    case SDone{}:
      2n
    case SUnanswered{}:
      2n

def sub_forward(+s: Sb.Sub, o: Sb.Out) -> Bool:
  match o:
    case Sb.Stays{}:
      True{}
    case Sb.Refused{y}:
      True{}
    case Sb.Moves{n}:
      Nat.is_lt(status_rank(sub_status(s)), status_rank(sub_status(n)))
