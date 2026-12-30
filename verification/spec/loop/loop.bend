import Base
import ../../bend/loop.bend as Lp

def state(r: Lp.St & Lp.Act) -> Lp.St:
  (s, a) = r
  s

def act(r: Lp.St & Lp.Act) -> Lp.Act:
  (s, a) = r
  a

def next(s: Lp.St, e: Lp.Ev) -> Lp.St:
  state(Lp.step(s, e))

def does(s: Lp.St, e: Lp.Ev) -> Lp.Act:
  act(Lp.step(s, e))

def phase(s: Lp.St) -> Lp.Phase:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      p

def iter(s: Lp.St) -> Nat:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      i

def left(s: Lp.St) -> Maybe<&2, Nat>:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      l

def deadline(s: Lp.St) -> Maybe<&2, Nat>:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      d

def cond(s: Lp.St) -> Lp.Cond:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      c

def body(s: Lp.St) -> String:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      b

def fails(s: Lp.St) -> Nat:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      f

def last(s: Lp.St) -> Lp.Last:
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      x

def is_on(p: Lp.Phase) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      True{}
    case Lp.Turn{}:
      True{}
    case Lp.Judging{}:
      True{}
    case Lp.Paused{}:
      True{}
    case Lp.Ended{w}:
      False{}

def is_turn(p: Lp.Phase) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      False{}
    case Lp.Turn{}:
      True{}
    case Lp.Judging{}:
      False{}
    case Lp.Paused{}:
      False{}
    case Lp.Ended{w}:
      False{}

def is_judging(p: Lp.Phase) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      False{}
    case Lp.Turn{}:
      False{}
    case Lp.Judging{}:
      True{}
    case Lp.Paused{}:
      False{}
    case Lp.Ended{w}:
      False{}

def end_is_satisfied(w: Lp.End) -> Bool:
  match w:
    case Lp.Satisfied{}:
      True{}
    case Lp.CheckBroke{}:
      False{}
    case Lp.OutOfTurns{}:
      False{}
    case Lp.OutOfTime{}:
      False{}
    case Lp.TurnsFailed{}:
      False{}
    case Lp.OutOfBudget{}:
      False{}
    case Lp.Stopped{}:
      False{}

def is_satisfied(p: Lp.Phase) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      False{}
    case Lp.Turn{}:
      False{}
    case Lp.Judging{}:
      False{}
    case Lp.Paused{}:
      False{}
    case Lp.Ended{w}:
      end_is_satisfied(w)

def is_paused(p: Lp.Phase) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      False{}
    case Lp.Turn{}:
      False{}
    case Lp.Judging{}:
      False{}
    case Lp.Paused{}:
      True{}
    case Lp.Ended{w}:
      False{}

def is_enter(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      True{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      False{}
    case Lp.Restart{}:
      False{}

def is_judged(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      True{}
    case Lp.Restart{}:
      False{}

def is_abort(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      True{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      False{}
    case Lp.Restart{}:
      False{}

def is_user(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      True{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      True{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      False{}
    case Lp.Restart{}:
      False{}

def no_enter(h: List<&2, Lp.Ev>) -> Bool:
  match h:
    case Nil{}:
      True{}
    case Con{e, t}:
      Bool.and(Bool.not(is_enter(e)), no_enter(t))

def unattended(h: List<&2, Lp.Ev>) -> Bool:
  match h:
    case Nil{}:
      True{}
    case Con{e, t}:
      Bool.and(Bool.not(is_user(e)), unattended(t))

def out_ran(o: Lp.Out) -> Bool:
  match o:
    case Lp.Ran{}:
      True{}
    case Lp.Errored{}:
      False{}

def is_ran(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      out_ran(o)
    case Lp.Judged{k, ev, b, now, fu}:
      False{}
    case Lp.Restart{}:
      False{}

def none_ran(h: List<&2, Lp.Ev>) -> Bool:
  match h:
    case Nil{}:
      True{}
    case Con{e, t}:
      Bool.and(Bool.not(is_ran(e)), none_ran(t))

def blocked(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      b
    case Lp.Judged{k, ev, b, now, fu}:
      b
    case Lp.Restart{}:
      False{}

def unfunded(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      Bool.not(fu)
    case Lp.Judged{k, ev, b, now, fu}:
      Bool.not(fu)
    case Lp.Restart{}:
      False{}

def past(e: Lp.Ev, d: Nat) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      True{}
    case Lp.Abort{}:
      True{}
    case Lp.Prompt{t}:
      True{}
    case Lp.Settled{k, o, b, now, fu}:
      Nat.is_le(d, now)
    case Lp.Judged{k, ev, b, now, fu}:
      Nat.is_le(d, now)
    case Lp.Restart{}:
      True{}

def once(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      True{}
    case Lp.Abort{}:
      True{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      Bool.not(b)
    case Lp.Judged{k, ev, b, now, fu}:
      Bool.not(b)
    case Lp.Restart{}:
      False{}

def has_cond(c: Lp.Cond) -> Bool:
  match c:
    case Lp.NoCond{}:
      False{}
    case Lp.Until{cmd}:
      True{}
    case Lp.While{cmd}:
      True{}
    case Lp.Stated{u, t}:
      True{}

def exited_with(ev: Lp.Evid, n: Nat) -> Bool:
  match ev:
    case Lp.Exited{code}:
      Nat.is_eq(code, n)
    case Lp.NoStatus{}:
      False{}
    case Lp.TimedOut{}:
      False{}
    case Lp.SpawnFailed{}:
      False{}
    case Lp.Cancelled{}:
      False{}
    case Lp.Ruled{met}:
      False{}
    case Lp.Unruled{}:
      False{}

def same(a: Bool, b: Bool) -> Bool:
  match a:
    case True{}:
      b
    case False{}:
      Bool.not(b)

def ruled_with(ev: Lp.Evid, m: Bool) -> Bool:
  match ev:
    case Lp.Exited{code}:
      False{}
    case Lp.NoStatus{}:
      False{}
    case Lp.TimedOut{}:
      False{}
    case Lp.SpawnFailed{}:
      False{}
    case Lp.Cancelled{}:
      False{}
    case Lp.Ruled{met}:
      same(met, m)
    case Lp.Unruled{}:
      False{}

def exited_failing(ev: Lp.Evid) -> Bool:
  match ev:
    case Lp.Exited{+code}:
      Bool.not(Bool.or(Nat.is_eq(code, 0n), Bool.or(Nat.is_eq(code, 126n), Nat.is_eq(code, 127n))))
    case Lp.NoStatus{}:
      False{}
    case Lp.TimedOut{}:
      False{}
    case Lp.SpawnFailed{}:
      False{}
    case Lp.Cancelled{}:
      False{}
    case Lp.Ruled{met}:
      False{}
    case Lp.Unruled{}:
      False{}

def shows_stop(c: Lp.Cond, ev: Lp.Evid) -> Bool:
  match c:
    case Lp.NoCond{}:
      False{}
    case Lp.Until{cmd}:
      exited_with(ev, 0n)
    case Lp.While{cmd}:
      exited_failing(ev)
    case Lp.Stated{u, t}:
      ruled_with(ev, u)

def shows_go(c: Lp.Cond, ev: Lp.Evid) -> Bool:
  match c:
    case Lp.NoCond{}:
      False{}
    case Lp.Until{cmd}:
      exited_failing(ev)
    case Lp.While{cmd}:
      exited_with(ev, 0n)
    case Lp.Stated{u, t}:
      ruled_with(ev, Bool.not(u))

def decides(ev: Lp.Evid) -> Bool:
  match ev:
    case Lp.Exited{code}:
      True{}
    case Lp.NoStatus{}:
      True{}
    case Lp.TimedOut{}:
      True{}
    case Lp.SpawnFailed{}:
      True{}
    case Lp.Cancelled{}:
      False{}
    case Lp.Ruled{met}:
      True{}
    case Lp.Unruled{}:
      True{}

def fresh_check(+s: Lp.St, k: Nat, b: Bool, shows: Bool) -> Bool:
  Bool.and(is_judging(phase(s)), Bool.and(Nat.is_eq(k, iter(s)), Bool.and(Bool.not(b), shows)))

def confirms(+s: Lp.St, e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      fresh_check(s, k, b, shows_stop(cond(s), ev))
    case Lp.Restart{}:
      False{}

def refutes(+s: Lp.St, e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      False{}
    case Lp.Stop{}:
      False{}
    case Lp.Abort{}:
      False{}
    case Lp.Prompt{t}:
      False{}
    case Lp.Settled{k, o, b, now, fu}:
      False{}
    case Lp.Judged{k, ev, b, now, fu}:
      fresh_check(s, k, b, shows_go(cond(s), ev))
    case Lp.Restart{}:
      False{}

def newly_satisfied(+s: Lp.St, e: Lp.Ev) -> Bool:
  Bool.and(Bool.not(is_satisfied(phase(s))), is_satisfied(phase(next(s, e))))

def is_submit(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      False{}
    case Lp.Submit{i, t}:
      True{}
    case Lp.Adopt{i}:
      False{}
    case Lp.Judge{i}:
      False{}
    case Lp.Resume{i, t}:
      False{}
    case Lp.Report{w}:
      False{}
    case Lp.Defer{}:
      False{}

def is_report(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      False{}
    case Lp.Submit{i, t}:
      False{}
    case Lp.Adopt{i}:
      False{}
    case Lp.Judge{i}:
      False{}
    case Lp.Resume{i, t}:
      False{}
    case Lp.Report{w}:
      True{}
    case Lp.Defer{}:
      False{}

def starts(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      False{}
    case Lp.Submit{i, t}:
      True{}
    case Lp.Adopt{i}:
      True{}
    case Lp.Judge{i}:
      True{}
    case Lp.Resume{i, t}:
      True{}
    case Lp.Report{w}:
      False{}
    case Lp.Defer{}:
      False{}

def waits(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      True{}
    case Lp.Submit{i, t}:
      False{}
    case Lp.Adopt{i}:
      False{}
    case Lp.Judge{i}:
      False{}
    case Lp.Resume{i, t}:
      False{}
    case Lp.Report{w}:
      False{}
    case Lp.Defer{}:
      True{}

def is_rest(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      True{}
    case Lp.Submit{i, t}:
      False{}
    case Lp.Adopt{i}:
      False{}
    case Lp.Judge{i}:
      False{}
    case Lp.Resume{i, t}:
      False{}
    case Lp.Report{w}:
      False{}
    case Lp.Defer{}:
      False{}

def is_judge(a: Lp.Act) -> Bool:
  match a:
    case Lp.Rest{}:
      False{}
    case Lp.Submit{i, t}:
      False{}
    case Lp.Adopt{i}:
      False{}
    case Lp.Judge{i}:
      True{}
    case Lp.Resume{i, t}:
      False{}
    case Lp.Report{w}:
      False{}
    case Lp.Defer{}:
      False{}

def moves_on(p: Lp.Phase, a: Lp.Act) -> Bool:
  match p:
    case Lp.Off{}:
      False{}
    case Lp.Armed{}:
      False{}
    case Lp.Turn{}:
      is_submit(a)
    case Lp.Judging{}:
      is_judge(a)
    case Lp.Paused{}:
      False{}
    case Lp.Ended{w}:
      is_report(a)

def after(h: List<&2, Lp.Ev>, s: Lp.St) -> Lp.St:
  match h:
    case Nil{}:
      s
    case Con{e, t}:
      after(t, next(s, e))

def acts(h: List<&2, Lp.Ev>, +s: Lp.St) -> List<&2, Lp.Act>:
  match h:
    case Nil{}:
      Nil{}
    case Con{+e, t}:
      does(s, e) <> acts(t, next(s, e))

def one_if(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def submits(as: List<&2, Lp.Act>) -> Nat:
  match as:
    case Nil{}:
      0n
    case Con{a, t}:
      Nat.add(one_if(is_submit(a)), submits(t))

def reports(as: List<&2, Lp.Act>) -> Nat:
  match as:
    case Nil{}:
      0n
    case Con{a, t}:
      Nat.add(one_if(is_report(a)), reports(t))

def none_starts(as: List<&2, Lp.Act>) -> Bool:
  match as:
    case Nil{}:
      True{}
    case Con{a, t}:
      Bool.and(Bool.not(starts(a)), none_starts(t))

def all_rest(as: List<&2, Lp.Act>) -> Bool:
  match as:
    case Nil{}:
      True{}
    case Con{a, t}:
      Bool.and(is_rest(a), all_rest(t))

def TextIs(a: Lp.Act, b: String) -> Type:
  match a:
    case Lp.Rest{}:
      Unit
    case Lp.Submit{i, t}:
      {t == b : String}
    case Lp.Adopt{i}:
      Unit
    case Lp.Judge{i}:
      Unit
    case Lp.Resume{i, t}:
      {t == b : String}
    case Lp.Report{w}:
      Unit
    case Lp.Defer{}:
      Unit

def TextsAre(as: List<&2, Lp.Act>, b: String) -> Type:
  match as:
    case Nil{}:
      Unit
    case Con{a, t}:
      TextIs(a, b) & TextsAre(t, b)
