import Base
import ../../bend/work_list.bend as Wl

def same(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n 0n:
      True{}
    case 0n 1n+y:
      False{}
    case 1n+x 0n:
      False{}
    case 1n+x 1n+y:
      same(x, y)

def le(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n b:
      True{}
    case 1n+x 0n:
      False{}
    case 1n+x 1n+y:
      le(x, y)

def member(+k: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(same(k, x), member(k, t))

def rising(xs: List<&2, Nat>, lo: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      +y = x
      Bool.and(le(lo, y), rising(t, 1n+y))

def ascending(xs: List<&2, Nat>) -> Bool:
  rising(xs, 0n)

def all_done(done: List<&2, Bool>) -> Bool:
  match done:
    case Nil{}:
      True{}
    case d <> t:
      Bool.and(d, all_done(t))

def open_at(done: List<&2, Bool>, k: Nat) -> Bool:
  match done k:
    case Nil{} k:
      False{}
    case d <> t 0n:
      Bool.not(d)
    case d <> t 1n+j:
      open_at(t, j)

def finished(o: Wl.Outcome) -> Bool:
  match o:
    case Wl.Finished{}:
      True{}
    case Wl.Stopped{xs}:
      False{}

def left(o: Wl.Outcome) -> List<&2, Nat>:
  match o:
    case Wl.Finished{}:
      []
    case Wl.Stopped{xs}:
      xs
