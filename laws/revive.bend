import Base
import ../bend/revive.bend as Rv
import ../bend/ffi_revive.bend as FR
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law revive_after_refresh:
  for +h: Nat
  for pos: {Nat.is_lt(0n, h) == True{} : Bool}
  for +b: Nat
  for +c: Nat
  for +d: Nat
  for soon: {Nat.is_le(d, b) == True{} : Bool}
  {Rv.fresh(Nat.add(h, b), Rv.age(h, c, d)) == True{} : Bool}

def rv_since(c: Nat, h: Nat) -> Nat:
  Nat.mod(c, h)

def rv_age(h: Nat, c: Nat, d: Nat) -> Nat:
  Nat.add(rv_since(c, h), d)

law revive_age_exact:
  for +h: Nat
  for +c: Nat
  for +d: Nat
  {Rv.age(h, c, d) == rv_age(h, c, d) : Nat}

law revive_since_exact:
  for +h: Nat
  for +r: Nat
  for +c: Nat
  for at: {rv_since(r, h) == r : Nat}
  {Rv.since(c, h, r) == rv_since(Nat.add(r, c), h) : Nat}

law revive_tick_exact:
  for +h: Nat
  for +r: Nat
  for at: {rv_since(r, h) == r : Nat}
  {Rv.tick(h, r) == rv_since(1n+r, h) : Nat}

def rv_spell_bool(b: Bool, rest: String) -> String:
  Wr.put_bool(b, rest)

def rv_spell_lease(l: Maybe<&2, Nat>, rest: String) -> String:
  match l:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{p}:
      Wr.put_nat(1n, Wr.put_nat(p, rest))

def rv_spell_busy(b: Rv.Busy, rest: String) -> String:
  match b:
    case Rv.NoBusy{}:
      Wr.put_nat(0n, rest)
    case Rv.Unread{}:
      Wr.put_nat(1n, rest)
    case Rv.Stamp{at}:
      Wr.put_nat(2n, Wr.put_nat(at, rest))

def rv_spell(f: Rv.Facts) -> String:
  match f:
    case Rv.Facts{fl, a, l, b, n, m, k}:
      Wr.put_bool(fl, Wr.put_bool(a, rv_spell_lease(l, rv_spell_busy(b, Wr.put_nat(n, Wr.put_nat(m, Wr.put_nat(k, "")))))))

def rv_lease_fits(l: Maybe<&2, Nat>) -> Bool:
  match l:
    case None{}:
      True{}
    case Some{p}:
      LawsBase.wire_fits(p)

def rv_busy_fits(b: Rv.Busy) -> Bool:
  match b:
    case Rv.NoBusy{}:
      True{}
    case Rv.Unread{}:
      True{}
    case Rv.Stamp{at}:
      LawsBase.wire_fits(at)

def rv_fits(f: Rv.Facts) -> Bool:
  match f:
    case Rv.Facts{fl, a, l, b, n, m, k}:
      Bool.and(rv_lease_fits(l), Bool.and(rv_busy_fits(b), Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(k)))))

def rv_fresh.of(past: Bool, at: Nat, now: Nat, max: Nat, skew: Nat) -> Bool:
  match past:
    case True{}:
      Nat.is_le(Nat.sub(now, at), max)
    case False{}:
      Nat.is_le(Nat.sub(at, now), skew)

def rv_fresh(+at: Nat, +now: Nat, max: Nat, skew: Nat) -> Bool:
  rv_fresh.of(Nat.is_le(at, now), at, now, max, skew)

def rv_reply.fresh(ok: Bool) -> String:
  match ok:
    case True{}:
      Wr.put_nat(0n, "")
    case False{}:
      Wr.put_nat(5n, "")

def rv_reply.busy(b: Rv.Busy, now: Nat, max: Nat, skew: Nat) -> String:
  match b:
    case Rv.NoBusy{}:
      Wr.put_nat(4n, "")
    case Rv.Unread{}:
      Wr.put_nat(5n, "")
    case Rv.Stamp{at}:
      rv_reply.fresh(rv_fresh(at, now, max, skew))

def rv_reply(f: Rv.Facts) -> String:
  match f:
    case Rv.Facts{fl, a, l, b, n, m, k}:
      match fl:
        case True{}:
          Wr.put_nat(1n, "")
        case False{}:
          match a:
            case True{}:
              Wr.put_nat(2n, "")
            case False{}:
              match l:
                case Some{p}:
                  Wr.put_nat(3n, Wr.put_nat(p, ""))
                case None{}:
                  rv_reply.busy(b, n, m, k)

def rv_read.k(fl: Bool, a: Bool, l: Maybe<&2, Nat>, b: Rv.Busy, n: Nat, m: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{k, s}:
      Wr.Got{Rv.Facts{fl, a, l, b, n, m, k}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.m(fl: Bool, a: Bool, l: Maybe<&2, Nat>, b: Rv.Busy, n: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{m, s}:
      rv_read.k(fl, a, l, b, n, m, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.n(fl: Bool, a: Bool, l: Maybe<&2, Nat>, b: Rv.Busy, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{n, s}:
      rv_read.m(fl, a, l, b, n, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.at(fl: Bool, a: Bool, l: Maybe<&2, Nat>, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{at, s}:
      rv_read.n(fl, a, l, Rv.Stamp{at}, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.busy.tag(fl: Bool, a: Bool, l: Maybe<&2, Nat>, t: Nat, s: String) -> Wr.Dec<Rv.Facts>:
  match t:
    case 0n:
      rv_read.n(fl, a, l, Rv.NoBusy{}, Wr.get_nat(s))
    case 1n:
      rv_read.n(fl, a, l, Rv.Unread{}, Wr.get_nat(s))
    case 2n:
      rv_read.at(fl, a, l, Wr.get_nat(s))
    case 3n+p:
      Wr.Bad{}

def rv_read.busy(fl: Bool, a: Bool, l: Maybe<&2, Nat>, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{t, s}:
      rv_read.busy.tag(fl, a, l, t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.pid(fl: Bool, a: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{p, s}:
      rv_read.busy(fl, a, Some{p}, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.lease.tag(fl: Bool, a: Bool, t: Nat, s: String) -> Wr.Dec<Rv.Facts>:
  match t:
    case 0n:
      rv_read.busy(fl, a, None{}, Wr.get_nat(s))
    case 1n:
      rv_read.pid(fl, a, Wr.get_nat(s))
    case 2n+p:
      Wr.Bad{}

def rv_read.lease(fl: Bool, a: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{t, s}:
      rv_read.lease.tag(fl, a, t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.archived(fl: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{a, s}:
      rv_read.lease(fl, a, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.failed(r: Wr.Dec<Bool>) -> Wr.Dec<Rv.Facts>:
  match r:
    case Wr.Got{fl, s}:
      rv_read.archived(fl, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rv_read.end(whole: Bool, f: Rv.Facts) -> Maybe<&2, Rv.Facts>:
  match whole:
    case True{}:
      Some{f}
    case False{}:
      None{}

def rv_read.whole(r: Wr.Dec<Rv.Facts>) -> Maybe<&2, Rv.Facts>:
  match r:
    case Wr.Got{f, s}:
      rv_read.end(Wr.end(s), f)
    case Wr.Bad{}:
      None{}

def rv_read(s: String) -> Maybe<&2, Rv.Facts>:
  rv_read.whole(rv_read.failed(Wr.get_bool(s)))

law revive_ffi_answers:
  for +f: Rv.Facts
  for fits: {rv_fits(f) == True{} : Bool}
  {FR.ffi(rv_spell(f)) == rv_reply(f) : String}

law revive_ffi_reads:
  for +s: String
  for +f: Rv.Facts
  for got: {rv_read(s) == Some{f} : Maybe<&2, Rv.Facts>}
  {FR.ffi(s) == rv_reply(f) : String}

law revive_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FR.ffi(s)) == False{} : Bool}
  exs f: Rv.Facts
  {s == rv_spell(f) : String} & {rv_fits(f) == True{} : Bool}

law revive_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FR.ffi(s)) == True{} : Bool}
  {FR.ffi(s) == Wr.err("revive: malformed request") : String}

law revive_veto_ages_as_model:
  for +at: Nat
  for +a: Nat
  for +m: Nat
  for +k: Nat
  {Rv.veto(Rv.Facts{False{}, False{}, None{}, Rv.Stamp{at}, Nat.add(at, a), m, k}) == Rv.veto.fresh(Rv.fresh(m, a)) : Rv.Veto}

law revive_ffi_ages_as_model:
  for +at: Nat
  for +a: Nat
  for +m: Nat
  for +k: Nat
  for fits: {rv_fits(Rv.Facts{False{}, False{}, None{}, Rv.Stamp{at}, Nat.add(at, a), m, k}) == True{} : Bool}
  {FR.ffi(rv_spell(Rv.Facts{False{}, False{}, None{}, Rv.Stamp{at}, Nat.add(at, a), m, k})) == rv_reply.fresh(Rv.fresh(m, a)) : String}

law revive_ffi_example:
  {FR.ffi("FF0,2,10,15,1800,60,") == "0," : String} &
  {FR.ffi("FF1,77,2,10,15,1800,60,") == "3,77," : String} &
  {FR.ffi("TT1,77,2,10,15,1800,60,") == "1," : String} &
  {FR.ffi("FT0,2,10,15,1800,60,") == "2," : String} &
  {FR.ffi("FF0,2,76,15,1800,60,") == "5," : String} &
  {FR.ffi("FF0,2,75,15,1800,60,") == "0," : String} &
  {FR.ffi("FF0,2,0,1800,1800,60,") == "0," : String} &
  {FR.ffi("FF0,2,0,1801,1800,60,") == "5," : String} &
  {FR.ffi("FF0,0,15,1800,60,") == "4," : String} &
  {FR.ffi("FF0,1,15,1800,60,") == "5," : String} &
  {FR.ffi("FF0,0,15,1800,60,x") == Wr.err("revive: malformed request") : String}
