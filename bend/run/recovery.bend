import Base
import ./state.bend as RnState
import ../stop.bend as Stop

def again.eq(eq: Bool, k: Nat) -> Nat:
  match eq:
    case True{}:
      2n+k
    case False{}:
      1n

def again(same: Nat, +last: Nat, +h: Nat) -> Nat:
  match same:
    case 0n:
      1n
    case 1n+k:
      again.eq(Nat.is_eq(last, h), k)

type RCfg is Data:
  RCfg{long: Nat, leak: Nat, redirect: Nat, repeat: Nat}

def RCfg.long(c: RCfg) -> Nat:
  match c:
    case RCfg{long, leak, redirect, repeat}:
      long

def RCfg.leak(c: RCfg) -> Nat:
  match c:
    case RCfg{long, leak, redirect, repeat}:
      leak

def RCfg.redirect(c: RCfg) -> Nat:
  match c:
    case RCfg{long, leak, redirect, repeat}:
      redirect

def RCfg.repeat(c: RCfg) -> Nat:
  match c:
    case RCfg{long, leak, redirect, repeat}:
      repeat

def below(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n 0n:
      False{}
    case 0n 1n+q:
      True{}
    case 1n+p 0n:
      False{}
    case 1n+p 1n+q:
      below(p, q)

type Rk is Data:
  Free{}
  Longs{}
  Leaks{}
  Loops{}
  Empties{}

type Out is Data:
  Leak{rebuilt: Bool, h: Nat, kept: Bool}
  Ran{h: Nat, kept: Bool}
  Noted{}
  Said{}
  Answer{}
  Other{}
  Empty{}
  Think{shrink: Bool, lower: Bool}

type Rec is Data:
  Rec{k: Rk, row: Nat, same: Nat, last: Nat}

def ran.same(kept: Bool, m: Nat) -> Nat:
  match kept:
    case True{}:
      m
    case False{}:
      1n

def Rec.same(r: Rec) -> Nat:
  match r:
    case Rec{k, row, same, last}:
      same

type Act is Data:
  Pass{}
  Exec{}
  Redo{}
  Quit{}
  Shrink{}
  Lower{}

def Act.reply(a: Act, pass: RnState.Reply) -> RnState.Reply:
  match a:
    case Pass{}:
      pass
    case Exec{}:
      RnState.Calls{}
    case Redo{}:
      RnState.Error{False{}, True{}}
    case Quit{}:
      RnState.Error{False{}, False{}}
    case Shrink{}:
      RnState.Overflow{True{}}
    case Lower{}:
      RnState.Error{False{}, True{}}

type Dec is Data:
  Dec{act: Act, r: Rec}

def Dec.act(d: Dec) -> Act:
  match d:
    case Dec{act, r}:
      act

def Dec.r(d: Dec) -> Rec:
  match d:
    case Dec{act, r}:
      r

def Rk.longs(k: Rk, row: Nat) -> Nat:
  match k:
    case Free{}:
      0n
    case Longs{}:
      row
    case Leaks{}:
      0n
    case Loops{}:
      0n
    case Empties{}:
      0n

def Rk.leaks(k: Rk, row: Nat) -> Nat:
  match k:
    case Free{}:
      0n
    case Longs{}:
      0n
    case Leaks{}:
      row
    case Loops{}:
      0n
    case Empties{}:
      0n

def Rk.loops(k: Rk, row: Nat) -> Nat:
  match k:
    case Free{}:
      0n
    case Longs{}:
      0n
    case Leaks{}:
      0n
    case Loops{}:
      row
    case Empties{}:
      0n

def Rk.empties(k: Rk, row: Nat) -> Nat:
  match k:
    case Free{}:
      0n
    case Longs{}:
      0n
    case Leaks{}:
      0n
    case Loops{}:
      0n
    case Empties{}:
      row

def rec.think.note(under: Bool, lowers: Bool, +n: Nat, +same: Nat, +last: Nat, r: Rec) -> Dec:
  match under:
    case True{}:
      Dec{Redo{}, Rec{Longs{}, 1n+n, same, last}}
    case False{}:
      match lowers:
        case True{}:
          Dec{Lower{}, Rec{Longs{}, 1n+n, same, last}}
        case False{}:
          Dec{Quit{}, r}

def rec.think(shrink: Bool, under: Bool, lowers: Bool, +n: Nat, +same: Nat, +last: Nat, r: Rec) -> Dec:
  match shrink:
    case True{}:
      Dec{Shrink{}, r}
    case False{}:
      rec.think.note(under, lowers, n, same, last, r)

def margin() -> Nat:
  8192n

def bound(+window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat) -> Bool:
  Bool.or(Nat.is_eq(window, 0n), Bool.and(Nat.is_lt(out, catalog), Nat.is_le(window, Nat.add(Nat.add(prompt, out), margin()))))

def full(+window: Nat, +catalog: Nat, +prompt: Nat, +out: Nat, cuttable: Bool) -> Bool:
  Bool.and(cuttable, bound(window, catalog, prompt, out))

def rec.leak(under: Bool, +n: Nat, +same: Nat, +last: Nat, r: Rec) -> Dec:
  match under:
    case True{}:
      Dec{Redo{}, Rec{Leaks{}, 1n+n, same, last}}
    case False{}:
      Dec{Quit{}, r}

def rec.empty(under: Bool, +n: Nat, +same: Nat, +last: Nat, r: Rec) -> Dec:
  match under:
    case True{}:
      Dec{Redo{}, Rec{Empties{}, 1n+n, same, last}}
    case False{}:
      Dec{Quit{}, r}

def rec.ran(fresh: Bool, under: Bool, kept: Bool, +m: Nat, +h: Nat, +n: Nat, +same: Nat, +last: Nat, r: Rec) -> Dec:
  match fresh under:
    case True{} under:
      Dec{Exec{}, Rec{Free{}, 0n, ran.same(kept, m), h}}
    case False{} True{}:
      Dec{Redo{}, Rec{Loops{}, 1n+n, same, last}}
    case False{} False{}:
      Dec{Quit{}, r}

def rec.go(+rc: RCfg, o: Out, +k: Rk, +row: Nat, +same: Nat, +last: Nat) -> Dec:
  match o:
    case Leak{rebuilt, +h, kept}:
      match rebuilt:
        case True{}:
          rec.ran(below(again(same, last, h), RCfg.repeat(rc)), below(Rk.loops(k, row), RCfg.redirect(rc)), kept, again(same, last, h), h, Rk.loops(k, row), same, last, Rec{k, row, same, last})
        case False{}:
          rec.leak(below(Rk.leaks(k, row), RCfg.leak(rc)), Rk.leaks(k, row), same, last, Rec{k, row, same, last})
    case Ran{+h, kept}:
      rec.ran(below(again(same, last, h), RCfg.repeat(rc)), below(Rk.loops(k, row), RCfg.redirect(rc)), kept, again(same, last, h), h, Rk.loops(k, row), same, last, Rec{k, row, same, last})
    case Noted{}:
      Dec{Pass{}, Rec{Free{}, 0n, same, last}}
    case Said{}:
      Dec{Pass{}, Rec{k, row, 0n, last}}
    case Answer{}:
      Dec{Pass{}, Rec{Free{}, 0n, 0n, last}}
    case Other{}:
      Dec{Pass{}, Rec{k, row, same, last}}
    case Empty{}:
      rec.empty(below(Rk.empties(k, row), Stop.empty_cap()), Rk.empties(k, row), same, last, Rec{k, row, same, last})
    case Think{shrink, lower}:
      rec.think(shrink, below(Rk.longs(k, row), RCfg.long(rc)), Bool.and(lower, Nat.is_eq(Rk.longs(k, row), RCfg.long(rc))), Rk.longs(k, row), same, last, Rec{k, row, same, last})

def Rec.step(+rc: RCfg, o: Out, r: Rec) -> Dec:
  match r:
    case Rec{k, row, same, last}:
      rec.go(rc, o, k, row, same, last)

def Rec.init() -> Rec:
  Rec{Free{}, 0n, 0n, 0n}

def Rec.go(os: List<&2, Out>, +rc: RCfg, r: Rec) -> Rec:
  match os:
    case Nil{}:
      r
    case o <> rest:
      Rec.go(rest, rc, Dec.r(Rec.step(rc, o, r)))

def Rec.run(+rc: RCfg, os: List<&2, Out>) -> Rec:
  Rec.go(os, rc, Rec.init())

def Rk.capped(+rc: RCfg, k: Rk, row: Nat) -> Bool:
  match k:
    case Free{}:
      True{}
    case Longs{}:
      below(row, 2n+RCfg.long(rc))
    case Leaks{}:
      below(row, 1n+RCfg.leak(rc))
    case Loops{}:
      below(row, 1n+RCfg.redirect(rc))
    case Empties{}:
      below(row, 1n+Stop.empty_cap())

def Rec.capped(+rc: RCfg, r: Rec) -> Bool:
  match r:
    case Rec{k, row, same, last}:
      Rk.capped(rc, k, row)

def Act.runs(a: Act) -> Bool:
  match a:
    case Pass{}:
      False{}
    case Exec{}:
      True{}
    case Redo{}:
      False{}
    case Quit{}:
      False{}
    case Shrink{}:
      False{}
    case Lower{}:
      False{}

def Out.stuck(o: Out) -> Bool:
  match o:
    case Leak{rebuilt, h, kept}:
      True{}
    case Ran{h, kept}:
      True{}
    case Noted{}:
      False{}
    case Said{}:
      False{}
    case Answer{}:
      False{}
    case Other{}:
      False{}
    case Empty{}:
      True{}
    case Think{shrink, lower}:
      True{}

def Act.helps(a: Act) -> Bool:
  match a:
    case Pass{}:
      False{}
    case Exec{}:
      True{}
    case Redo{}:
      True{}
    case Quit{}:
      True{}
    case Shrink{}:
      True{}
    case Lower{}:
      True{}
