import Base
import ../../../bend/wire.bend as Wr
import ../../../bend/wire_flat.bend as Fl
import ./nat.bend as LLogicNat

def wo_peek(s: String) -> Wr.Tok & String:
  match s:
    case SNil{}:
      (Wr.Other{}, SNil{})
    case SCon{c, t}:
      (Wr.tok(c), t)

def wo_end(ts: Wr.Tok & String, ds: List<&2, Nat>) -> Wr.Dec<Nat>:
  (t, s) = ts
  match t:
    case Wr.Dig{d}:
      Wr.Bad{}
    case Wr.Comma{}:
      Wr.Got{LLogicNat.wo_value(ds), s}
    case Wr.Other{}:
      Wr.Bad{}

def wo_go(k: Nat, ts: Wr.Tok & String, ds: List<&2, Nat>) -> Wr.Dec<Nat>:
  match k:
    case 0n:
      wo_end(ts, ds)
    case 1n+j:
      (t, s) = ts
      match t:
        case Wr.Dig{d}:
          wo_go(j, wo_peek(s), d <> ds)
        case Wr.Comma{}:
          Wr.Got{LLogicNat.wo_value(ds), s}
        case Wr.Other{}:
          Wr.Bad{}

def wo_lead(d: Nat, ts: Wr.Tok & String) -> Wr.Dec<Nat>:
  match d:
    case 0n:
      wo_end(ts, [0n])
    case 1n+p:
      wo_go(13n, ts, [1n+p])

def wo_first(ts: Wr.Tok & String) -> Wr.Dec<Nat>:
  (t, s) = ts
  match t:
    case Wr.Dig{d}:
      wo_lead(d, wo_peek(s))
    case Wr.Comma{}:
      Wr.Bad{}
    case Wr.Other{}:
      Wr.Bad{}

def wo_get_nat(s: String) -> Wr.Dec<Nat>:
  wo_first(wo_peek(s))

def wo_take_cons(c: Char, r: Wr.Dec<String>) -> Wr.Dec<String>:
  match r:
    case Wr.Got{a, s}:
      Wr.Got{SCon{c, a}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def wo_take(n: Nat, s: String) -> Wr.Dec<String>:
  match n:
    case 0n:
      Wr.Got{SNil{}, s}
    case 1n+m:
      match s:
        case SNil{}:
          Wr.Bad{}
        case SCon{c, t}:
          wo_take_cons(c, wo_take(m, t))

def wr_tfix(acc: String, r: Wr.Dec<String>) -> Wr.Dec<String>:
  match r:
    case Wr.Got{a, s}:
      Wr.Got{String.reverse.go(acc, a), s}
    case Wr.Bad{}:
      Wr.Bad{}

def wr_tfix_cons(-acc: String, -c: Char, r: Wr.Dec<String>) ->
  {wr_tfix(SCon{c, acc}, r) == wr_tfix(acc, wo_take_cons(c, r)) : Wr.Dec<String>}:
  match r:
    case Wr.Got{a, s}:
      {==}
    case Wr.Bad{}:
      {==}

def wr_tfix_nil(r: Wr.Dec<String>) -> {wr_tfix(SNil{}, r) == r : Wr.Dec<String>}:
  match r:
    case Wr.Got{a, s}:
      {==}
    case Wr.Bad{}:
      {==}

def fe.lists_of(t: List<&2, List<&2, Nat>>) -> Fl.St:
  match t:
    case Nil{}:
      Fl.Start{}
    case xs <> d:
      Fl.Mid{xs, d}
