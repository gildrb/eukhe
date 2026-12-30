import Base
import ../bend/auth_flight.bend as F
import ../bend/ffi_auth_read.bend as FR
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ar_ask_tag(a: F.Ask) -> Nat:
  match a:
    case F.AskLoad{}:
      0n
    case F.AskCheck{}:
      1n
    case F.AskStore{}:
      2n

def ar_spell_read(r: F.Read) -> String:
  match r:
    case F.Unread{}:
      Wr.put_nat(0n, "")
    case F.NoCred{}:
      Wr.put_nat(1n, "")
    case F.NotOauth{}:
      Wr.put_nat(2n, "")
    case F.Oauth{e}:
      Wr.put_nat(3n, Wr.put_nat(e, ""))

def ar_spell(a: F.Ask, now: Nat, r: F.Read) -> String:
  Wr.put_nat(ar_ask_tag(a), Wr.put_nat(now, ar_spell_read(r)))

def ar_spell_q(q: F.Query) -> String:
  match q:
    case F.Query{a, now, r}:
      ar_spell(a, now, r)

def ar_read_fits(r: F.Read) -> Bool:
  match r:
    case F.Unread{}:
      True{}
    case F.NoCred{}:
      True{}
    case F.NotOauth{}:
      True{}
    case F.Oauth{e}:
      LawsBase.wire_fits(e)

def ar_fits_q(q: F.Query) -> Bool:
  match q:
    case F.Query{a, now, r}:
      Bool.and(ar_read_fits(r), LawsBase.wire_fits(now))

def ar_fresh(now: Nat, r: F.Read) -> Bool:
  match r:
    case F.Unread{}:
      False{}
    case F.NoCred{}:
      False{}
    case F.NotOauth{}:
      False{}
    case F.Oauth{e}:
      Nat.is_lt(now, e)

def ar_pick(b: Bool, yes: Nat, no: Nat) -> String:
  match b:
    case True{}:
      Wr.put_nat(yes, "")
    case False{}:
      Wr.put_nat(no, "")

def ar_reply.load(now: Nat, r: F.Read) -> String:
  match r:
    case F.Unread{}:
      Wr.put_nat(2n, "")
    case F.NoCred{}:
      Wr.put_nat(2n, "")
    case F.NotOauth{}:
      Wr.put_nat(2n, "")
    case F.Oauth{e}:
      ar_pick(Nat.is_lt(now, e), 0n, 1n)

def ar_reply(a: F.Ask, +now: Nat, +r: F.Read) -> String:
  match a:
    case F.AskLoad{}:
      ar_reply.load(now, r)
    case F.AskCheck{}:
      ar_pick(ar_fresh(now, r), 0n, 1n)
    case F.AskStore{}:
      ar_pick(ar_fresh(now, r), 3n, 4n)

def ar_code.whole(whole: Bool, t: Nat) -> Maybe<&2, Nat>:
  match whole:
    case True{}:
      Some{t}
    case False{}:
      None{}

def ar_code.go(r: Wr.Dec<Nat>) -> Maybe<&2, Nat>:
  match r:
    case Wr.Got{t, s}:
      ar_code.whole(Wr.end(s), t)
    case Wr.Bad{}:
      None{}

def ar_code(s: String) -> Maybe<&2, Nat>:
  ar_code.go(Wr.get_nat(s))

def ar_load_leg(m: Maybe<&2, Nat>, c: Nat) -> F.Leg:
  match m:
    case None{}:
      F.Load{}
    case Some{t}:
      match t:
        case 0n:
          F.Served{None{}, F.Ok{c}}
        case 1n:
          F.Board{}
        case 2n+q:
          F.Load{}

def ar_check_leg(m: Maybe<&2, Nat>, f: Nat, c: Nat) -> F.Leg:
  match m:
    case None{}:
      F.Load{}
    case Some{t}:
      match t:
        case 0n:
          F.Land{f, F.Ok{c}}
        case 1n:
          F.Fetch{f}
        case 2n+q:
          F.Load{}

def ar_store_adv(m: Maybe<&2, Nat>, +f: Nat, +p: Nat, +c: Nat, +fresh: Bool, fl: Bool, ld: List<&2, F.Out>, n: Nat) -> F.Adv:
  match m:
    case None{}:
      F.Adv{F.Load{}, F.W{F.Sto{p, fresh}, fl, ld, n}}
    case Some{t}:
      match t:
        case 0n:
          F.Adv{F.Load{}, F.W{F.Sto{p, fresh}, fl, ld, n}}
        case 1n:
          F.Adv{F.Load{}, F.W{F.Sto{p, fresh}, fl, ld, n}}
        case 2n:
          F.Adv{F.Load{}, F.W{F.Sto{p, fresh}, fl, ld, n}}
        case 3n:
          F.Adv{F.Land{f, F.Ok{p}}, F.W{F.Sto{p, True{}}, fl, ld, n}}
        case 4n:
          F.Adv{F.Land{f, F.Ok{c}}, F.W{F.Sto{c, True{}}, fl, ld, n}}
        case 5n+q:
          F.Adv{F.Load{}, F.W{F.Sto{p, fresh}, fl, ld, n}}

law auth_read_answers:
  for +a: F.Ask
  for +now: Nat
  for +r: F.Read
  for fnow: {LawsBase.wire_fits(now) == True{} : Bool}
  for fr: {ar_read_fits(r) == True{} : Bool}
  {FR.ffi(ar_spell(a, now, r)) == ar_reply(a, now, r) : String}

law auth_read_left_over:
  for +a: F.Ask
  for +now: Nat
  for +r: F.Read
  for +c: Char
  for +t: String
  for fnow: {LawsBase.wire_fits(now) == True{} : Bool}
  for fr: {ar_read_fits(r) == True{} : Bool}
  {FR.ffi(String.append(ar_spell(a, now, r), SCon{c, t})) == Wr.err("auth_read: malformed request") : String}

law auth_read_spelled:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FR.ffi(s)) == False{} : Bool}
  exs q: F.Query
  {s == ar_spell_q(q) : String} & {ar_fits_q(q) == True{} : Bool}

law auth_read_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FR.ffi(s)) == True{} : Bool}
  {FR.ffi(s) == Wr.err("auth_read: malformed request") : String}

law auth_read_load_is_model:
  for +now: Nat
  for +e: Nat
  for +c: Nat
  for +w: F.W
  for fnow: {LawsBase.wire_fits(now) == True{} : Bool}
  for fe: {LawsBase.wire_fits(e) == True{} : Bool}
  {ar_load_leg(ar_code(FR.ffi(ar_spell(F.AskLoad{}, now, F.Oauth{e}))), c) == F.Adv.l(F.adv.load(F.Sto{c, ar_fresh(now, F.Oauth{e})}, w)) : F.Leg}

law auth_read_check_is_model:
  for +now: Nat
  for +r: F.Read
  for +f: Nat
  for +c: Nat
  for +w: F.W
  for fnow: {LawsBase.wire_fits(now) == True{} : Bool}
  for fr: {ar_read_fits(r) == True{} : Bool}
  {ar_check_leg(ar_code(FR.ffi(ar_spell(F.AskCheck{}, now, r))), f, c) == F.Adv.l(F.adv.check(f, F.Sto{c, ar_fresh(now, r)}, w)) : F.Leg}

law auth_read_store_is_model:
  for +now: Nat
  for +r: F.Read
  for +f: Nat
  for +p: Nat
  for +c: Nat
  for +fl: Bool
  for +ld: List<&2, F.Out>
  for +n: Nat
  for fnow: {LawsBase.wire_fits(now) == True{} : Bool}
  for fr: {ar_read_fits(r) == True{} : Bool}
  {ar_store_adv(ar_code(FR.ffi(ar_spell(F.AskStore{}, now, r))), f, p, c, ar_fresh(now, r), fl, ld, n) == F.adv.store(f, c, F.W{F.Sto{p, ar_fresh(now, r)}, fl, ld, n}) : F.Adv}

law auth_read_example:
  {[FR.ffi("0,5,3,9,"), FR.ffi("0,9,3,9,"), FR.ffi("0,5,1,"), FR.ffi("1,5,2,"), FR.ffi("1,5,3,9,"), FR.ffi("2,5,3,9,"), FR.ffi("2,9,3,9,"), FR.ffi("2,5,0,")] == ["0,", "1,", "2,", "1,", "0,", "3,", "4,", "4,"] : List<&2, String>} &
  {[FR.ffi("3,5,0,"), FR.ffi("0,5,4,"), FR.ffi("0,5,0,x")] == [Wr.err("auth_read: malformed request"), Wr.err("auth_read: malformed request"), Wr.err("auth_read: malformed request")] : List<&2, String>}
