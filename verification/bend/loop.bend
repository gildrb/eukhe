import Base

type Cond is Data:
  NoCond{}
  Until{cmd: String}
  While{cmd: String}
  Stated{until: Bool, text: String}

type Evid is Data:
  Exited{code: Nat}
  NoStatus{}
  TimedOut{}
  SpawnFailed{}
  Cancelled{}
  Ruled{met: Bool}
  Unruled{}

type Verdict is Data:
  Confirmed{}
  Refuted{}
  Broken{}
  Unjudged{}

type End is Data:
  Satisfied{}
  CheckBroke{}
  OutOfTurns{}
  OutOfTime{}
  TurnsFailed{}
  OutOfBudget{}
  Stopped{}

type Phase is Data:
  Off{}
  Armed{}
  Turn{}
  Judging{}
  Paused{}
  Ended{why: End}

type Limit is Data:
  NoLimit{}
  Count{n: Nat}
  Span{ms: Nat}

type Out is Data:
  Ran{}
  Errored{}

type Last is Data:
  NoCheck{}
  Check{at: Nat, ev: Evid}

type St is Data:
  St{phase: Phase, iter: Nat, left: Maybe<&2, Nat>, deadline: Maybe<&2, Nat>, cond: Cond, body: String, fails: Nat, last: Last}

type Ev is Data:
  Enter{limit: Limit, cond: Cond, prompt: Maybe<&2, String>, now: Nat}
  Stop{}
  Abort{}
  Prompt{text: String}
  Settled{iter: Nat, out: Out, blocked: Bool, now: Nat, funded: Bool}
  Judged{iter: Nat, ev: Evid, blocked: Bool, now: Nat, funded: Bool}
  Restart{}

type Act is Data:
  Rest{}
  Submit{iter: Nat, text: String}
  Adopt{iter: Nat}
  Judge{iter: Nat}
  Resume{iter: Nat, text: String}
  Report{why: End}
  Defer{}

def cannot_run(+code: Nat) -> Bool:
  Bool.or(Nat.is_eq(code, 126n), Nat.is_eq(code, 127n))

def judge.nonzero(broke: Bool, v: Verdict) -> Verdict:
  match broke:
    case True{}:
      Broken{}
    case False{}:
      v

def judge.until(code: Nat) -> Verdict:
  match code:
    case 0n:
      Confirmed{}
    case 1n+k:
      judge.nonzero(cannot_run(1n+k), Refuted{})

def judge.while(code: Nat) -> Verdict:
  match code:
    case 0n:
      Refuted{}
    case 1n+k:
      judge.nonzero(cannot_run(1n+k), Confirmed{})

def judge.exit(until: Bool, code: Nat) -> Verdict:
  match until:
    case True{}:
      judge.until(code)
    case False{}:
      judge.while(code)

def judge(until: Bool, ev: Evid) -> Verdict:
  match ev:
    case Exited{code}:
      judge.exit(until, code)
    case NoStatus{}:
      Broken{}
    case TimedOut{}:
      Broken{}
    case SpawnFailed{}:
      Broken{}
    case Cancelled{}:
      Unjudged{}
    case Ruled{met}:
      Broken{}
    case Unruled{}:
      Broken{}

def said.until(met: Bool) -> Verdict:
  match met:
    case True{}:
      Confirmed{}
    case False{}:
      Refuted{}

def said.while(met: Bool) -> Verdict:
  match met:
    case True{}:
      Refuted{}
    case False{}:
      Confirmed{}

def said.met(until: Bool, met: Bool) -> Verdict:
  match until:
    case True{}:
      said.until(met)
    case False{}:
      said.while(met)

def said(until: Bool, ev: Evid) -> Verdict:
  match ev:
    case Exited{code}:
      Broken{}
    case NoStatus{}:
      Broken{}
    case TimedOut{}:
      Broken{}
    case SpawnFailed{}:
      Broken{}
    case Cancelled{}:
      Unjudged{}
    case Ruled{met}:
      said.met(until, met)
    case Unruled{}:
      Broken{}

def classify.command(until: Bool, word: String) -> Cond:
  match until:
    case True{}:
      Until{word}
    case False{}:
      While{word}

def classify.found(until: Bool, word: String, raw: String, found: Bool) -> Cond:
  match found:
    case True{}:
      classify.command(until, word)
    case False{}:
      Stated{until, raw}

def classify(until: Bool, word: String, raw: String, quoted: Bool, found: Bool) -> Cond:
  match quoted:
    case True{}:
      classify.command(until, word)
    case False{}:
      classify.found(until, word, raw, found)

def tired(fails: Nat) -> Bool:
  match fails:
    case 0n:
      False{}
    case 1n:
      False{}
    case 2n:
      False{}
    case 3n+k:
      True{}

def on(p: Phase) -> Bool:
  match p:
    case Off{}:
      False{}
    case Armed{}:
      True{}
    case Turn{}:
      True{}
    case Judging{}:
      True{}
    case Paused{}:
      True{}
    case Ended{why}:
      False{}

def in_turn(p: Phase) -> Bool:
  match p:
    case Off{}:
      False{}
    case Armed{}:
      False{}
    case Turn{}:
      True{}
    case Judging{}:
      False{}
    case Paused{}:
      False{}
    case Ended{why}:
      False{}

def in_judging(p: Phase) -> Bool:
  match p:
    case Off{}:
      False{}
    case Armed{}:
      False{}
    case Turn{}:
      False{}
    case Judging{}:
      True{}
    case Paused{}:
      False{}
    case Ended{why}:
      False{}

def spent.nat(n: Nat) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n+p:
      False{}

def spent(left: Maybe<&2, Nat>) -> Bool:
  match left:
    case None{}:
      False{}
    case Some{n}:
      spent.nat(n)

def late(deadline: Maybe<&2, Nat>, now: Nat) -> Bool:
  match deadline:
    case None{}:
      False{}
    case Some{d}:
      Nat.is_le(d, now)

def less.nat(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+p:
      p

def less(left: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match left:
    case None{}:
      None{}
    case Some{n}:
      Some{less.nat(n)}

def halt.time(late: Bool) -> Maybe<&2, End>:
  match late:
    case True{}:
      Some{OutOfTime{}}
    case False{}:
      None{}

def halt.turns(spent: Bool, late: Bool) -> Maybe<&2, End>:
  match spent:
    case True{}:
      Some{OutOfTurns{}}
    case False{}:
      halt.time(late)

def halt.budget(funded: Bool, spent: Bool, late: Bool) -> Maybe<&2, End>:
  match funded:
    case True{}:
      halt.turns(spent, late)
    case False{}:
      Some{OutOfBudget{}}

def halt.fails(tired: Bool, funded: Bool, spent: Bool, late: Bool) -> Maybe<&2, End>:
  match tired:
    case True{}:
      Some{TurnsFailed{}}
    case False{}:
      halt.budget(funded, spent, late)

def halt(fails: Nat, funded: Bool, left: Maybe<&2, Nat>, deadline: Maybe<&2, Nat>, now: Nat) -> Maybe<&2, End>:
  halt.fails(tired(fails), funded, spent(left), late(deadline, now))

def advance.on(h: Maybe<&2, End>, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, +b: String, f: Nat, x: Last) -> St & Act:
  match h:
    case Some{+why}:
      (St{Ended{why}, i, l, d, c, b, f, x}, Report{why})
    case None{}:
      (St{Turn{}, 1n+i, less(l), d, c, b, f, x}, Submit{1n+i, b})

def advance(+i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, c: Cond, +b: String, +f: Nat, x: Last, now: Nat, funded: Bool) -> St & Act:
  advance.on(halt(f, funded, l, d, now), i, l, d, c, b, f, x)

def turns(lim: Limit) -> Maybe<&2, Nat>:
  match lim:
    case NoLimit{}:
      None{}
    case Count{n}:
      Some{n}
    case Span{ms}:
      None{}

def digits.go(f: Nat, q: Nat) -> Nat:
  match f:
    case 0n:
      0n
    case 1n+g:
      match q:
        case 0n:
          0n
        case 1n+p:
          +m = {1n+p : Nat}
          1n+digits.go(g, Nat.div(m, 10n))

def fits(n: Nat) -> Bool:
  +m = n
  Nat.is_le(1n+digits.go(m, Nat.div(m, 10n)), 14n)

def until.cut(ok: Bool, t: Nat) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{t}
    case False{}:
      None{}

def until(lim: Limit, now: Nat) -> Maybe<&2, Nat>:
  match lim:
    case NoLimit{}:
      None{}
    case Count{n}:
      None{}
    case Span{ms}:
      +t = Nat.add(now, ms)
      until.cut(fits(t), t)

def start(+lim: Limit, c: Cond, pr: Maybe<&2, String>, now: Nat) -> St & Act:
  match pr:
    case None{}:
      (St{Armed{}, 0n, turns(lim), until(lim, now), c, "", 0n, NoCheck{}}, Rest{})
    case Some{+t}:
      (St{Turn{}, 1n, turns(lim), until(lim, now), c, t, 0n, NoCheck{}}, Submit{1n, t})

def enter(live: Bool, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, lim: Limit, c2: Cond, pr: Maybe<&2, String>, now: Nat) -> St & Act:
  match live:
    case True{}:
      (St{Ended{Stopped{}}, i, l, d, c, b, f, x}, Report{Stopped{}})
    case False{}:
      start(lim, c2, pr, now)

def stop(live: Bool, p: Phase, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last) -> St & Act:
  match live:
    case True{}:
      (St{Ended{Stopped{}}, i, l, d, c, b, f, x}, Report{Stopped{}})
    case False{}:
      (St{p, i, l, d, c, b, f, x}, Rest{})

def abort(live: Bool, p: Phase, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last) -> St & Act:
  match live:
    case True{}:
      (St{Paused{}, i, l, d, c, "", f, x}, Rest{})
    case False{}:
      (St{p, i, l, d, c, b, f, x}, Rest{})

def prompt(live: Bool, p: Phase, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, t: String) -> St & Act:
  match live:
    case True{}:
      (St{Turn{}, 1n+i, l, d, c, t, 0n, x}, Adopt{1n+i})
    case False{}:
      (St{p, i, l, d, c, b, f, x}, Rest{})

def gate(c: Cond, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, b: String, f: Nat, x: Last, now: Nat, funded: Bool) -> St & Act:
  match c:
    case NoCond{}:
      advance(i, l, d, NoCond{}, b, f, x, now, funded)
    case Until{cmd}:
      (St{Judging{}, i, l, d, Until{cmd}, b, f, x}, Judge{i})
    case While{cmd}:
      (St{Judging{}, i, l, d, While{cmd}, b, f, x}, Judge{i})
    case Stated{u, t}:
      (St{Judging{}, i, l, d, Stated{u, t}, b, f, x}, Judge{i})

def settled.out(out: Out, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, now: Nat, funded: Bool) -> St & Act:
  match out:
    case Ran{}:
      gate(c, i, l, d, b, 0n, x, now, funded)
    case Errored{}:
      gate(c, i, l, d, b, 1n+f, x, now, funded)

def settled.mine(blocked: Bool, out: Out, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, now: Nat, funded: Bool) -> St & Act:
  match blocked:
    case True{}:
      (St{Turn{}, i, l, d, c, b, f, x}, Defer{})
    case False{}:
      settled.out(out, i, l, d, c, b, f, x, now, funded)

def settled(mine: Bool, p: Phase, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, out: Out, blocked: Bool, now: Nat, funded: Bool) -> St & Act:
  match mine:
    case True{}:
      settled.mine(blocked, out, i, l, d, c, b, f, x, now, funded)
    case False{}:
      (St{p, i, l, d, c, b, f, x}, Rest{})

def judged.verdict(v: Verdict, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, ev: Evid, now: Nat, funded: Bool) -> St & Act:
  match v:
    case Confirmed{}:
      (St{Ended{Satisfied{}}, i, l, d, c, b, f, Check{i, ev}}, Report{Satisfied{}})
    case Refuted{}:
      advance(i, l, d, c, b, f, Check{i, ev}, now, funded)
    case Broken{}:
      (St{Ended{CheckBroke{}}, i, l, d, c, b, f, Check{i, ev}}, Report{CheckBroke{}})
    case Unjudged{}:
      (St{Judging{}, i, l, d, c, b, f, x}, Rest{})

def judged.cond(c: Cond, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, b: String, f: Nat, x: Last, +ev: Evid, now: Nat, funded: Bool) -> St & Act:
  match c:
    case NoCond{}:
      advance(i, l, d, NoCond{}, b, f, x, now, funded)
    case Until{cmd}:
      judged.verdict(judge(True{}, ev), i, l, d, Until{cmd}, b, f, x, ev, now, funded)
    case While{cmd}:
      judged.verdict(judge(False{}, ev), i, l, d, While{cmd}, b, f, x, ev, now, funded)
    case Stated{+u, t}:
      judged.verdict(said(u, ev), i, l, d, Stated{u, t}, b, f, x, ev, now, funded)

def judged.mine(blocked: Bool, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, ev: Evid, now: Nat, funded: Bool) -> St & Act:
  match blocked:
    case True{}:
      (St{Judging{}, i, l, d, c, b, f, x}, Defer{})
    case False{}:
      judged.cond(c, i, l, d, b, f, x, ev, now, funded)

def judged(mine: Bool, p: Phase, i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, ev: Evid, blocked: Bool, now: Nat, funded: Bool) -> St & Act:
  match mine:
    case True{}:
      judged.mine(blocked, i, l, d, c, b, f, x, ev, now, funded)
    case False{}:
      (St{p, i, l, d, c, b, f, x}, Rest{})

def restart(p: Phase, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, +b: String, f: Nat, x: Last) -> St & Act:
  match p:
    case Off{}:
      (St{Off{}, i, l, d, c, b, f, x}, Rest{})
    case Armed{}:
      (St{Armed{}, i, l, d, c, b, f, x}, Rest{})
    case Turn{}:
      (St{Turn{}, i, l, d, c, b, f, x}, Resume{i, b})
    case Judging{}:
      (St{Judging{}, i, l, d, c, b, f, x}, Judge{i})
    case Paused{}:
      (St{Paused{}, i, l, d, c, b, f, x}, Rest{})
    case Ended{why}:
      (St{Ended{why}, i, l, d, c, b, f, x}, Rest{})

def step.on(+p: Phase, +i: Nat, l: Maybe<&2, Nat>, d: Maybe<&2, Nat>, c: Cond, b: String, f: Nat, x: Last, e: Ev) -> St & Act:
  match e:
    case Enter{lim, c2, pr, now}:
      enter(on(p), i, l, d, c, b, f, x, lim, c2, pr, now)
    case Stop{}:
      stop(on(p), p, i, l, d, c, b, f, x)
    case Abort{}:
      abort(on(p), p, i, l, d, c, b, f, x)
    case Prompt{t}:
      prompt(on(p), p, i, l, d, c, b, f, x, t)
    case Settled{k, out, blocked, now, funded}:
      settled(Bool.and(in_turn(p), Nat.is_eq(k, i)), p, i, l, d, c, b, f, x, out, blocked, now, funded)
    case Judged{k, ev, blocked, now, funded}:
      judged(Bool.and(in_judging(p), Nat.is_eq(k, i)), p, i, l, d, c, b, f, x, ev, blocked, now, funded)
    case Restart{}:
      restart(p, i, l, d, c, b, f, x)

def step(s: St, e: Ev) -> St & Act:
  match s:
    case St{p, i, l, d, c, b, f, x}:
      step.on(p, i, l, d, c, b, f, x, e)
