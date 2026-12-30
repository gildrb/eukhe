import Base

type Verdict is Data:
  Confirmed{}
  Refuted{}
  Broken{}
  Unjudged{}

type Evidence is Data:
  Exited{code: Nat}
  NoStatus{}
  TimedOut{}
  SpawnFailed{}
  Cancelled{}

type Answer is Data:
  Yes{}
  No{}
  Unreadable{}
  Unavailable{}
  Stopped{}

type Slot is Data:
  Open{}
  Judged{verdict: Verdict, at: Nat}

type Actor is Data:
  Owner{}
  Worker{}
  Verifier{}

type Op is Data:
  Assign{n: Nat}
  Claim{}
  Record{rev: Nat, index: Nat, verdict: Verdict, at: Nat}

type Acc is Data:
  Acc{rev: Nat, slots: List<&2, Slot>, claimed: Bool, tries: Nat}

type Label is Data:
  Verified{}
  Failed{}
  Unverified{}
  Passed{}

type Action is Data:
  Rest{}
  Run{index: Nat}
  Return{}
  End{label: Label}

def grade_exit(same: Bool) -> Verdict:
  match same:
    case True{}:
      Confirmed{}
    case False{}:
      Refuted{}

def grade_run(expect: Nat, ev: Evidence) -> Verdict:
  match ev:
    case Exited{code}:
      grade_exit(Nat.is_eq(code, expect))
    case NoStatus{}:
      Broken{}
    case TimedOut{}:
      Broken{}
    case SpawnFailed{}:
      Broken{}
    case Cancelled{}:
      Unjudged{}

def grade_command(expect: Nat, intact: Bool, ev: Evidence) -> Verdict:
  match intact:
    case True{}:
      grade_run(expect, ev)
    case False{}:
      Refuted{}

def cannot_run(+code: Nat) -> Bool:
  Bool.or(Nat.is_eq(code, 126n), Nat.is_eq(code, 127n))

def grade_until.nonzero(broke: Bool) -> Verdict:
  match broke:
    case True{}:
      Broken{}
    case False{}:
      Refuted{}

def grade_until.code(code: Nat) -> Verdict:
  match code:
    case 0n:
      Confirmed{}
    case 1n+p:
      grade_until.nonzero(cannot_run(1n+p))

def grade_until(ev: Evidence) -> Verdict:
  match ev:
    case Exited{code}:
      grade_until.code(code)
    case NoStatus{}:
      Broken{}
    case TimedOut{}:
      Broken{}
    case SpawnFailed{}:
      Broken{}
    case Cancelled{}:
      Unjudged{}

def grade_judge(ans: Answer) -> Verdict:
  match ans:
    case Yes{}:
      Confirmed{}
    case No{}:
      Refuted{}
    case Unreadable{}:
      Broken{}
    case Unavailable{}:
      Broken{}
    case Stopped{}:
      Unjudged{}

def seen.at(same: Bool, v: Verdict) -> Verdict:
  match same:
    case True{}:
      v
    case False{}:
      Unjudged{}

def seen(now: Nat, s: Slot) -> Verdict:
  match s:
    case Open{}:
      Unjudged{}
    case Judged{v, at}:
      seen.at(Nat.is_eq(at, now), v)

def is_confirmed(v: Verdict) -> Bool:
  match v:
    case Confirmed{}:
      True{}
    case Refuted{}:
      False{}
    case Broken{}:
      False{}
    case Unjudged{}:
      False{}

def is_refuted(v: Verdict) -> Bool:
  match v:
    case Confirmed{}:
      False{}
    case Refuted{}:
      True{}
    case Broken{}:
      False{}
    case Unjudged{}:
      False{}

def holds(+now: Nat, slots: List<&2, Slot>) -> Bool:
  match slots:
    case Nil{}:
      True{}
    case Con{s, t}:
      Bool.and(is_confirmed(seen(now, s)), holds(now, t))

def refuted(+now: Nat, slots: List<&2, Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, t}:
      Bool.or(is_refuted(seen(now, s)), refuted(now, t))

def some(slots: List<&2, Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, t}:
      True{}

def confined() -> Bool:
  False{}

def label.good(conf: Bool) -> Label:
  match conf:
    case True{}:
      Verified{}
    case False{}:
      Passed{}

def label.of(conf: Bool, bad: Bool, good: Bool) -> Label:
  match bad:
    case True{}:
      Failed{}
    case False{}:
      match good:
        case True{}:
          label.good(conf)
        case False{}:
          Unverified{}

def label(+conf: Bool, +now: Nat, +slots: List<&2, Slot>) -> Label:
  label.of(conf, refuted(now, slots), Bool.and(some(slots), holds(now, slots)))

def exit.code(ok: Bool, base: Nat) -> Nat:
  match ok:
    case True{}:
      base
    case False{}:
      match base:
        case 0n:
          1n
        case 1n+p:
          1n+p

def exit(base: Nat, now: Nat, slots: List<&2, Slot>) -> Nat:
  exit.code(holds(now, slots), base)

def opens(n: Nat) -> List<&2, Slot>:
  match n:
    case 0n:
      Nil{}
    case 1n+p:
      Open{} <> opens(p)

def put.cons(h: Slot, r: Maybe<&2, List<&2, Slot>>) -> Maybe<&2, List<&2, Slot>>:
  match r:
    case None{}:
      None{}
    case Some{t}:
      Some{h <> t}

def put(i: Nat, s: Slot, slots: List<&2, Slot>) -> Maybe<&2, List<&2, Slot>>:
  match i:
    case 0n:
      match slots:
        case Nil{}:
          None{}
        case Con{h, t}:
          Some{s <> t}
    case 1n+p:
      match slots:
        case Nil{}:
          None{}
        case Con{h, t}:
          put.cons(h, put(p, s, t))

def max_checks() -> Nat:
  64n

def act.assign.fits(few: Bool, n: Nat, a: Acc) -> Bool & Acc:
  match few:
    case True{}:
      match a:
        case Acc{rev, slots, claimed, tries}:
          (True{}, Acc{1n+rev, opens(n), False{}, 0n})
    case False{}:
      (False{}, a)

def act.assign(who: Actor, +n: Nat, a: Acc) -> Bool & Acc:
  match who:
    case Owner{}:
      act.assign.fits(Nat.is_le(n, max_checks()), n, a)
    case Worker{}:
      (False{}, a)
    case Verifier{}:
      (False{}, a)

def act.claim(a: Acc) -> Bool & Acc:
  match a:
    case Acc{rev, slots, claimed, tries}:
      (True{}, Acc{rev, slots, True{}, tries})

def act.put(r: Maybe<&2, List<&2, Slot>>, rev: Nat, old: List<&2, Slot>, claimed: Bool, tries: Nat) -> Bool & Acc:
  match r:
    case None{}:
      (False{}, Acc{rev, old, claimed, tries})
    case Some{slots}:
      (True{}, Acc{rev, slots, claimed, tries})

def act.stamp(same: Bool, i: Nat, s: Slot, rev: Nat, +slots: List<&2, Slot>, claimed: Bool, tries: Nat) -> Bool & Acc:
  match same:
    case True{}:
      act.put(put(i, s, slots), rev, slots, claimed, tries)
    case False{}:
      (False{}, Acc{rev, slots, claimed, tries})

def act.record(who: Actor, of: Nat, i: Nat, s: Slot, a: Acc) -> Bool & Acc:
  match who:
    case Owner{}:
      (False{}, a)
    case Worker{}:
      (False{}, a)
    case Verifier{}:
      match a:
        case Acc{+rev, slots, claimed, tries}:
          act.stamp(Nat.is_eq(of, rev), i, s, rev, slots, claimed, tries)

def act(who: Actor, op: Op, a: Acc) -> Bool & Acc:
  match op:
    case Assign{n}:
      act.assign(who, n, a)
    case Claim{}:
      act.claim(a)
    case Record{of, i, v, at}:
      act.record(who, of, i, Judged{v, at}, a)

def judged(now: Nat, s: Slot) -> Bool:
  match s:
    case Open{}:
      False{}
    case Judged{v, at}:
      Nat.is_eq(at, now)

def due.pick(done: Bool, i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match done:
    case True{}:
      rest
    case False{}:
      Some{i}

def due(+now: Nat, slots: List<&2, Slot>, +i: Nat) -> Maybe<&2, Nat>:
  match slots:
    case Nil{}:
      None{}
    case Con{s, t}:
      due.pick(judged(now, s), i, due(now, t, 1n+i))

def settle.failed(room: Bool, rev: Nat, slots: List<&2, Slot>, tries: Nat) -> Action & Acc:
  match room:
    case True{}:
      (Return{}, Acc{rev, slots, False{}, 1n+tries})
    case False{}:
      (End{Failed{}}, Acc{rev, slots, False{}, 0n})

def retry(v: Verdict) -> Bool:
  match v:
    case Confirmed{}:
      False{}
    case Refuted{}:
      False{}
    case Broken{}:
      True{}
    case Unjudged{}:
      True{}

def again(now: Nat, s: Slot) -> Bool:
  match s:
    case Open{}:
      False{}
    case Judged{v, at}:
      Bool.and(retry(v), Nat.is_eq(at, now))

def reopen.pick(open: Bool, s: Slot) -> Slot:
  match open:
    case True{}:
      Open{}
    case False{}:
      s

def reopen(+now: Nat, slots: List<&2, Slot>) -> List<&2, Slot>:
  match slots:
    case Nil{}:
      Nil{}
    case Con{+s, t}:
      reopen.pick(again(now, s), s) <> reopen(now, t)

def settle.broken(room: Bool, now: Nat, rev: Nat, slots: List<&2, Slot>, tries: Nat) -> Action & Acc:
  match room:
    case True{}:
      (Return{}, Acc{rev, reopen(now, slots), False{}, 1n+tries})
    case False{}:
      (End{Unverified{}}, Acc{rev, slots, False{}, 0n})

def settle.open(any: Bool, room: Bool, now: Nat, rev: Nat, slots: List<&2, Slot>, tries: Nat) -> Action & Acc:
  match any:
    case True{}:
      settle.broken(room, now, rev, slots, tries)
    case False{}:
      (End{Unverified{}}, Acc{rev, slots, False{}, 0n})

def settle(l: Label, now: Nat, cap: Nat, rev: Nat, +slots: List<&2, Slot>, +tries: Nat) -> Action & Acc:
  match l:
    case Verified{}:
      (End{Verified{}}, Acc{rev, slots, False{}, 0n})
    case Failed{}:
      settle.failed(Nat.is_lt(tries, cap), rev, slots, tries)
    case Unverified{}:
      settle.open(some(slots), Nat.is_lt(tries, cap), now, rev, slots, tries)
    case Passed{}:
      (End{Passed{}}, Acc{rev, slots, False{}, 0n})

def advance.go(conf: Bool, d: Maybe<&2, Nat>, +now: Nat, cap: Nat, rev: Nat, +slots: List<&2, Slot>, tries: Nat) -> Action & Acc:
  match d:
    case Some{i}:
      (Run{i}, Acc{rev, slots, True{}, tries})
    case None{}:
      settle(label(conf, now, slots), now, cap, rev, slots, tries)

def advance(conf: Bool, +now: Nat, cap: Nat, a: Acc) -> Action & Acc:
  match a:
    case Acc{rev, +slots, claimed, tries}:
      match claimed:
        case False{}:
          (Rest{}, Acc{rev, slots, False{}, tries})
        case True{}:
          advance.go(conf, due(now, slots, 0n), now, cap, rev, slots, tries)

def claims.fresh(ended: Bool) -> Bool:
  match ended:
    case True{}:
      False{}
    case False{}:
      True{}

def claims.open(checked: Bool, ended: Bool) -> Bool:
  match checked:
    case True{}:
      claims.fresh(ended)
    case False{}:
      False{}

def claims.free(claimed: Bool, checked: Bool, ended: Bool) -> Bool:
  match claimed:
    case True{}:
      True{}
    case False{}:
      claims.open(checked, ended)

def claims(held: Bool, checked: Bool, claimed: Bool, ended: Bool) -> Bool:
  match held:
    case True{}:
      False{}
    case False{}:
      claims.free(claimed, checked, ended)
