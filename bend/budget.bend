import Base

type Amt is Data:
  Amt{cost: Nat, tok: Nat, calls: Nat, reqs: Nat}

type Dim is Data:
  Cost{}
  Tok{}
  Time{}
  Calls{}
  Reqs{}

type Ask is Data:
  Ask{amt: Amt, ms: Nat}

type Hold is Data:
  Hold{id: Nat, amt: Amt}

type Phase is Data:
  Working{}
  WrapUp{}
  Exhausted{}

type Acct is Data:
  Acct{free: Amt, spent: Amt, lent: Amt, over: Amt, holds: List<&2, Hold>, until: Nat}

type Use is Data:
  Work{}
  Final{}
  Side{}

type Why is Data:
  Short{dim: Dim}
  Held{}
  Stopped{}

type Grant is Data:
  Granted{index: Nat, ask: Ask, acct: Acct, low: Bool}
  Refused{why: Why, phase: Phase}

type Carve is Data:
  Carved{parent: Acct, child: Acct}
  Kept{why: Why}

type Close is Data:
  Closed{parent: Acct, child: Acct}
  Busy{}

def zero() -> Amt:
  Amt{0n, 0n, 0n, 0n}

def add4(a: Amt, b: Amt) -> Amt:
  match a b:
    case Amt{ac, ak, an, ar} Amt{bc, bk, bn, br}:
      Amt{Nat.add(ac, bc), Nat.add(ak, bk), Nat.add(an, bn), Nat.add(ar, br)}

def sub4(a: Amt, b: Amt) -> Amt:
  match a b:
    case Amt{ac, ak, an, ar} Amt{bc, bk, bn, br}:
      Amt{Nat.sub(ac, bc), Nat.sub(ak, bk), Nat.sub(an, bn), Nat.sub(ar, br)}

def is_zero4(a: Amt) -> Bool:
  match a:
    case Amt{c, k, n, r}:
      Bool.and(Nat.is_eq(c, 0n), Bool.and(Nat.is_eq(k, 0n), Bool.and(Nat.is_eq(n, 0n), Nat.is_eq(r, 0n))))

def plus(a: Ask, b: Ask) -> Ask:
  match a b:
    case Ask{ax, am} Ask{bx, bm}:
      Ask{add4(ax, bx), Nat.add(am, bm)}

def need(use: Use, base: Ask, keep: Ask, c: Ask) -> Ask:
  match use:
    case Work{}:
      plus(plus(c, base), keep)
    case Final{}:
      plus(c, base)
    case Side{}:
      plus(plus(c, base), keep)

def lack.at(ok: Bool, d: Dim, rest: Maybe<&2, Dim>) -> Maybe<&2, Dim>:
  match ok:
    case True{}:
      rest
    case False{}:
      Some{d}

def lack(n: Ask, f: Amt, now: Nat, until: Nat) -> Maybe<&2, Dim>:
  match n:
    case Ask{x, nm}:
      match x f:
        case Amt{nc, nk, nn, nr} Amt{fc, fk, fn, fr}:
          lack.at(Nat.is_le(nc, fc), Cost{}, lack.at(Nat.is_le(nk, fk), Tok{}, lack.at(Nat.is_le(Nat.add(now, nm), until), Time{}, lack.at(Nat.is_le(nn, fn), Calls{}, lack.at(Nat.is_le(nr, fr), Reqs{}, None{})))))

type Pick is Data:
  Fit{index: Nat, ask: Ask}
  NoFit{dim: Dim}

def pick.one(l: Maybe<&2, Dim>, i: Nat, c: Ask) -> Pick:
  match l:
    case None{}:
      Fit{i, c}
    case Some{d}:
      NoFit{d}

def pick.or(l: Maybe<&2, Dim>, i: Nat, c: Ask, rest: Pick) -> Pick:
  match l:
    case None{}:
      Fit{i, c}
    case Some{d}:
      rest

def pick(less: List<&2, Ask>, +use: Use, +base: Ask, +keep: Ask, +free: Amt, +now: Nat, +until: Nat, +c: Ask, +i: Nat) -> Pick:
  match less:
    case Nil{}:
      pick.one(lack(need(use, base, keep, c), free, now, until), i, c)
    case Con{h, t}:
      pick.or(lack(need(use, base, keep, c), free, now, until), i, c, pick(t, use, base, keep, free, now, until, h, 1n+i))

def held.is(same: Bool, rest: Bool) -> Bool:
  match same:
    case True{}:
      True{}
    case False{}:
      rest

def held(+id: Nat, hs: List<&2, Hold>) -> Bool:
  match hs:
    case Nil{}:
      False{}
    case Con{h, t}:
      match h:
        case Hold{hid, amt}:
          held.is(Nat.is_eq(hid, id), held(id, t))

def owed.add(same: Bool, amt: Amt, rest: Amt) -> Amt:
  match same:
    case True{}:
      add4(amt, rest)
    case False{}:
      rest

def owed(+id: Nat, hs: List<&2, Hold>) -> Amt:
  match hs:
    case Nil{}:
      zero()
    case Con{h, t}:
      match h:
        case Hold{hid, amt}:
          owed.add(Nat.is_eq(hid, id), amt, owed(id, t))

def others.keep(same: Bool, h: Hold, rest: List<&2, Hold>) -> List<&2, Hold>:
  match same:
    case True{}:
      rest
    case False{}:
      h <> rest

def others(+id: Nat, hs: List<&2, Hold>) -> List<&2, Hold>:
  match hs:
    case Nil{}:
      Nil{}
    case Con{+h, t}:
      match h:
        case Hold{hid, amt}:
          others.keep(Nat.is_eq(hid, id), h, others(id, t))

def allows(p: Phase, k: Use) -> Bool:
  match p:
    case Working{}:
      True{}
    case WrapUp{}:
      match k:
        case Work{}:
          False{}
        case Final{}:
          True{}
        case Side{}:
          True{}
    case Exhausted{}:
      False{}

def after(k: Use, p: Phase) -> Phase:
  match k:
    case Work{}:
      WrapUp{}
    case Final{}:
      Exhausted{}
    case Side{}:
      p

def low.of(l: Maybe<&2, Dim>) -> Bool:
  match l:
    case None{}:
      False{}
    case Some{d}:
      True{}

def reserve.pick(p: Pick, +use: Use, phase: Phase, +id: Nat, +now: Nat, +base: Ask, +keep: Ask, +step: Ask, +free: Amt, spent: Amt, lent: Amt, over: Amt, holds: List<&2, Hold>, +until: Nat) -> Grant:
  match p:
    case Fit{i, +c}:
      match c:
        case Ask{+x, +m}:
          Granted{i, Ask{x, m}, Acct{sub4(free, x), spent, lent, over, Hold{id, x} <> holds, until}, low.of(lack(need(use, base, keep, plus(step, step)), free, now, until))}
    case NoFit{d}:
      Refused{Short{d}, after(use, phase)}

def reserve.held(h: Bool, +use: Use, phase: Phase, +id: Nat, +now: Nat, +base: Ask, +keep: Ask, +step: Ask, +want: Ask, less: List<&2, Ask>, +free: Amt, spent: Amt, lent: Amt, over: Amt, holds: List<&2, Hold>, +until: Nat) -> Grant:
  match h:
    case True{}:
      Refused{Held{}, phase}
    case False{}:
      reserve.pick(pick(less, use, base, keep, free, now, until, want, 0n), use, phase, id, now, base, keep, step, free, spent, lent, over, holds, until)

def reserve.open(ok: Bool, +use: Use, phase: Phase, +id: Nat, +now: Nat, +base: Ask, +keep: Ask, +step: Ask, +want: Ask, less: List<&2, Ask>, +free: Amt, spent: Amt, lent: Amt, over: Amt, +holds: List<&2, Hold>, +until: Nat) -> Grant:
  match ok:
    case True{}:
      reserve.held(held(id, holds), use, phase, id, now, base, keep, step, want, less, free, spent, lent, over, holds, until)
    case False{}:
      Refused{Stopped{}, phase}

def reserve(+use: Use, +phase: Phase, +id: Nat, +now: Nat, +base: Ask, +keep: Ask, +step: Ask, +want: Ask, less: List<&2, Ask>, a: Acct) -> Grant:
  match a:
    case Acct{free, spent, lent, over, holds, until}:
      reserve.open(allows(phase, use), use, phase, id, now, base, keep, step, want, less, free, spent, lent, over, holds, until)

def settle.take(+avail: Amt, +act: Amt, spent: Amt, lent: Amt, over: Amt, rest: List<&2, Hold>, until: Nat) -> Acct:
  Acct{sub4(avail, act), add4(spent, act), lent, add4(over, sub4(act, avail)), rest, until}

def settle.if(h: Bool, +id: Nat, +act: Amt, free: Amt, spent: Amt, lent: Amt, over: Amt, +holds: List<&2, Hold>, until: Nat) -> Acct:
  match h:
    case True{}:
      settle.take(add4(free, owed(id, holds)), act, spent, lent, over, others(id, holds), until)
    case False{}:
      Acct{free, spent, lent, over, holds, until}

def settle(+id: Nat, +act: Amt, a: Acct) -> Acct:
  match a:
    case Acct{free, spent, lent, over, +holds, until}:
      settle.if(held(id, holds), id, act, free, spent, lent, over, holds, until)

def carve.fit(l: Maybe<&2, Dim>, +now: Nat, +want: Ask, free: Amt, spent: Amt, lent: Amt, over: Amt, holds: List<&2, Hold>, until: Nat) -> Carve:
  match l:
    case None{}:
      match want:
        case Ask{+x, m}:
          Carved{Acct{sub4(free, x), spent, add4(lent, x), over, holds, until}, Acct{x, zero(), zero(), zero(), Nil{}, Nat.add(now, m)}}
    case Some{d}:
      Kept{Short{d}}

def carve(phase: Phase, +now: Nat, +want: Ask, base: Ask, a: Acct) -> Carve:
  match phase:
    case Working{}:
      match a:
        case Acct{+free, spent, lent, over, holds, +until}:
          carve.fit(lack(need(Final{}, base, Ask{zero(), 0n}, want), free, now, until), now, want, free, spent, lent, over, holds, until)
    case WrapUp{}:
      Kept{Stopped{}}
    case Exhausted{}:
      Kept{Stopped{}}

def close.idle(idle: Bool, +cf: Amt, +cs: Amt, +co: Amt, pf: Amt, ps: Amt, pl: Amt, po: Amt, ph: List<&2, Hold>, pu: Nat) -> Close:
  match idle:
    case True{}:
      +avail = add4(pf, cf)
      Closed{Acct{sub4(avail, co), add4(ps, cs), sub4(pl, sub4(add4(cf, cs), co)), add4(po, sub4(co, avail)), ph, pu}, Acct{zero(), zero(), zero(), zero(), Nil{}, 0n}}
    case False{}:
      Busy{}

def close.holds(hs: List<&2, Hold>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, t}:
      False{}

def close(child: Acct, parent: Acct) -> Close:
  match child parent:
    case Acct{cf, cs, cl, co, ch, cu} Acct{pf, ps, pl, po, ph, pu}:
      close.idle(Bool.and(close.holds(ch), is_zero4(cl)), cf, cs, co, pf, ps, pl, po, ph, pu)

def fund(+n: Ask, a: Acct) -> Acct:
  match n a:
    case Ask{+x, m} Acct{free, spent, lent, +over, holds, until}:
      Acct{add4(free, sub4(x, over)), spent, lent, sub4(over, x), holds, Nat.add(until, m)}
