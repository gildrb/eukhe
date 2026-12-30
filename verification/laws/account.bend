import Base
import ../bend/account.bend as Ac
import ../bend/ffi_account.bend as FAc
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ac_usable(+now: Nat, m: Ac.Mark) -> Bool:
  match m:
    case Ac.Free{}:
      True{}
    case Ac.Until{t}:
      Bool.not(Nat.is_lt(now, t))
    case Ac.Dead{}:
      False{}

def ac_none_usable(+now: Nat, ms: List<&2, Ac.Mark>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      Bool.and(Bool.not(ac_usable(now, m)), ac_none_usable(now, t))

def ac_all_after(+e: Nat, ms: List<&2, Ac.Mark>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      match m:
        case Ac.Free{}:
          False{}
        case Ac.Until{u}:
          Bool.and(Nat.is_lt(e, u), ac_all_after(e, t))
        case Ac.Dead{}:
          ac_all_after(e, t)

def ac_all_from(+e: Nat, ms: List<&2, Ac.Mark>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      match m:
        case Ac.Free{}:
          False{}
        case Ac.Until{u}:
          Bool.and(Nat.is_le(e, u), ac_all_from(e, t))
        case Ac.Dead{}:
          ac_all_from(e, t)

def ac_all_dead(ms: List<&2, Ac.Mark>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      match m:
        case Ac.Free{}:
          False{}
        case Ac.Until{u}:
          False{}
        case Ac.Dead{}:
          ac_all_dead(t)

def ac_may_wait(+now: Nat, +cap: Nat, +waits: Nat, +e: Nat) -> Bool:
  Bool.and(Nat.is_lt(0n, waits), Bool.not(Nat.is_lt(Nat.add(now, cap), e)))

def ac_mark_nats(m: Ac.Mark, rest: List<&2, Nat>) -> List<&2, Nat>:
  match m:
    case Ac.Free{}:
      0n <> rest
    case Ac.Until{t}:
      1n <> t <> rest
    case Ac.Dead{}:
      2n <> rest

def ac_marks_nats(ms: List<&2, Ac.Mark>) -> List<&2, Nat>:
  match ms:
    case Nil{}:
      []
    case m <> t:
      ac_mark_nats(m, ac_marks_nats(t))

def ac_nats(x: Ac.In) -> List<&2, Nat>:
  match x:
    case Ac.In{now, cap, waits, ms}:
      now <> cap <> waits <> ac_marks_nats(ms)

def ac_req(x: Ac.In, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, ac_nats(x), rest)

def ac_fits(+x: Ac.In) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ac_nats(x))), LawsBase.wire_nats_fit(ac_nats(x)))

def ac_reply(c: Ac.Choice) -> String:
  match c:
    case Ac.Use{a}:
      Wr.put_nat(0n, Wr.put_nat(a, ""))
    case Ac.Hold{a, until}:
      Wr.put_nat(1n, Wr.put_nat(a, Wr.put_nat(until, "")))
    case Ac.Quota{a, until}:
      Wr.put_nat(2n, Wr.put_nat(a, Wr.put_nat(until, "")))
    case Ac.Login{}:
      Wr.put_nat(3n, "")

law account_uses_first_usable:
  for +now: Nat
  for +cap: Nat
  for +waits: Nat
  for +p: List<&2, Ac.Mark>
  for +m: Ac.Mark
  for +rest: List<&2, Ac.Mark>
  for hp: {ac_none_usable(now, p) == True{} : Bool}
  for hm: {ac_usable(now, m) == True{} : Bool}
  {Ac.choose(Ac.In{now, cap, waits, List.append(&2, Ac.Mark, p, m <> rest)}) == Ac.Use{List.length(&2, Ac.Mark, p)} : Ac.Choice}

law account_waits_for_earliest:
  for +now: Nat
  for +cap: Nat
  for +waits: Nat
  for +p: List<&2, Ac.Mark>
  for +e: Nat
  for +rest: List<&2, Ac.Mark>
  for he: {Nat.is_lt(now, e) == True{} : Bool}
  for hp: {ac_all_after(e, p) == True{} : Bool}
  for hr: {ac_all_from(e, rest) == True{} : Bool}
  for hw: {ac_may_wait(now, cap, waits, e) == True{} : Bool}
  {Ac.choose(Ac.In{now, cap, waits, List.append(&2, Ac.Mark, p, Ac.Until{e} <> rest)}) == Ac.Hold{List.length(&2, Ac.Mark, p), e} : Ac.Choice}

law account_hands_on_past_wait:
  for +now: Nat
  for +cap: Nat
  for +waits: Nat
  for +p: List<&2, Ac.Mark>
  for +e: Nat
  for +rest: List<&2, Ac.Mark>
  for he: {Nat.is_lt(now, e) == True{} : Bool}
  for hp: {ac_all_after(e, p) == True{} : Bool}
  for hr: {ac_all_from(e, rest) == True{} : Bool}
  for hw: {ac_may_wait(now, cap, waits, e) == False{} : Bool}
  {Ac.choose(Ac.In{now, cap, waits, List.append(&2, Ac.Mark, p, Ac.Until{e} <> rest)}) == Ac.Quota{List.length(&2, Ac.Mark, p), e} : Ac.Choice}

law account_login_when_all_dead:
  for +now: Nat
  for +cap: Nat
  for +waits: Nat
  for +ms: List<&2, Ac.Mark>
  for h: {ac_all_dead(ms) == True{} : Bool}
  {Ac.choose(Ac.In{now, cap, waits, ms}) == Ac.Login{} : Ac.Choice}

law account_example:
  {[Ac.choose(Ac.In{10n, 25n, 1n, [Ac.Dead{}, Ac.Until{50n}, Ac.Free{}]}), Ac.choose(Ac.In{10n, 25n, 1n, [Ac.Dead{}, Ac.Until{10n}]}), Ac.choose(Ac.In{10n, 25n, 1n, [Ac.Until{40n}, Ac.Until{30n}, Ac.Until{30n}]}), Ac.choose(Ac.In{10n, 25n, 0n, [Ac.Until{40n}, Ac.Until{30n}, Ac.Until{30n}]}), Ac.choose(Ac.In{10n, 5n, 3n, [Ac.Until{40n}, Ac.Dead{}]}), Ac.choose(Ac.In{10n, 25n, 1n, [Ac.Dead{}, Ac.Dead{}]}), Ac.choose(Ac.In{10n, 25n, 1n, []})] == [Ac.Use{2n}, Ac.Use{1n}, Ac.Hold{1n, 30n}, Ac.Quota{1n, 30n}, Ac.Quota{0n, 40n}, Ac.Login{}, Ac.Login{}] : List<&2, Ac.Choice>}

law account_entry_parses:
  for +x: Ac.In
  {FAc.parse(ac_nats(x)) == Some{x} : Maybe<&2, Ac.In>}

law account_entry_is_model:
  for +x: Ac.In
  for h: {ac_fits(x) == True{} : Bool}
  {FAc.ffi(ac_req(x, "")) == ac_reply(Ac.choose(x)) : String}

law account_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FAc.ffi(s)) == False{} : Bool}
  exs x: Ac.In
  {s == ac_req(x, "") : String} & {ac_fits(x) == True{} : Bool}

law account_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FAc.ffi(s)) == True{} : Bool}
  {FAc.ffi(s) == Wr.err("account: malformed request") : String}

law account_entry_example:
  {[FAc.ffi("5,10,25,1,2,0,"), FAc.ffi("7,10,25,1,1,40,1,30,"), FAc.ffi("7,10,25,0,1,40,1,30,"), FAc.ffi("4,10,25,1,2,"), FAc.ffi("4,10,25,1,3,"), FAc.ffi("4,10,25,1,1,"), FAc.ffi("2,10,25,"), FAc.ffi("4,10,25,1,0,x")] == ["0,1,", "1,1,30,", "2,1,30,", "3,", Wr.err("account: malformed request"), Wr.err("account: malformed request"), Wr.err("account: malformed request"), Wr.err("account: malformed request")] : List<&2, String>}
