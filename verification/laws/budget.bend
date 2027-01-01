import Base
import ../bend/budget.bend as B
import ../bend/ffi_budget.bend as FBg
import ../bend/wire.bend as Wr
import ../spec/budget/ledger.bend as S
import ./base.bend as LawsBase

def sp_w_amt(x: B.Amt, rest: String) -> String:
  match x:
    case B.Amt{c, k, n, r}:
      Wr.put_nat(c, Wr.put_nat(k, Wr.put_nat(n, Wr.put_nat(r, rest))))

def sp_w_ask(x: B.Ask, rest: String) -> String:
  match x:
    case B.Ask{a, m}:
      sp_w_amt(a, Wr.put_nat(m, rest))

def sp_w_hold(h: B.Hold, rest: String) -> String:
  match h:
    case B.Hold{i, x}:
      Wr.put_nat(i, sp_w_amt(x, rest))

def sp_phase_tag(p: B.Phase) -> Nat:
  match p:
    case B.Working{}:
      0n
    case B.WrapUp{}:
      1n
    case B.Exhausted{}:
      2n

def sp_w_acct(a: B.Acct, rest: String) -> String:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      sp_w_amt(f, sp_w_amt(s, sp_w_amt(l, sp_w_amt(o, Wr.put_list(~B.Hold, ~sp_w_hold, h, Wr.put_nat(u, rest))))))

def sp_use_tag(u: B.Use) -> Nat:
  match u:
    case B.Work{}:
      0n
    case B.Final{}:
      1n
    case B.Side{}:
      2n

def sp_dim_tag(d: B.Dim) -> Nat:
  match d:
    case B.Cost{}:
      0n
    case B.Tok{}:
      1n
    case B.Time{}:
      2n
    case B.Calls{}:
      3n
    case B.Reqs{}:
      4n

def sp_w_req(q: FBg.Req, rest: String) -> String:
  match q:
    case FBg.QReserve{u, p, id, now, base, keep, step, want, less, a}:
      Wr.put_nat(0n, Wr.put_nat(sp_use_tag(u), Wr.put_nat(sp_phase_tag(p), Wr.put_nat(id, Wr.put_nat(now, sp_w_ask(base, sp_w_ask(keep, sp_w_ask(step, sp_w_ask(want, Wr.put_list(~B.Ask, ~sp_w_ask, less, sp_w_acct(a, rest)))))))))))
    case FBg.QSettle{id, act, a}:
      Wr.put_nat(1n, Wr.put_nat(id, sp_w_amt(act, sp_w_acct(a, rest))))
    case FBg.QCarve{p, now, want, base, a}:
      Wr.put_nat(2n, Wr.put_nat(sp_phase_tag(p), Wr.put_nat(now, sp_w_ask(want, sp_w_ask(base, sp_w_acct(a, rest))))))
    case FBg.QClose{c, p}:
      Wr.put_nat(3n, sp_w_acct(c, sp_w_acct(p, rest)))
    case FBg.QFund{n, a}:
      Wr.put_nat(4n, sp_w_ask(n, sp_w_acct(a, rest)))

def sp_w_why(w: B.Why, rest: String) -> String:
  match w:
    case B.Short{d}:
      Wr.put_nat(0n, Wr.put_nat(sp_dim_tag(d), rest))
    case B.Held{}:
      Wr.put_nat(1n, rest)
    case B.Stopped{}:
      Wr.put_nat(2n, rest)

def sp_w_grant(g: B.Grant) -> String:
  match g:
    case B.Granted{i, c, a, lo}:
      Wr.put_nat(0n, Wr.put_nat(i, sp_w_ask(c, sp_w_acct(a, Wr.put_bool(lo, "")))))
    case B.Refused{w, p}:
      Wr.put_nat(1n, sp_w_why(w, Wr.put_nat(sp_phase_tag(p), "")))

def sp_w_carve(c: B.Carve) -> String:
  match c:
    case B.Carved{p, k}:
      Wr.put_nat(0n, sp_w_acct(p, sp_w_acct(k, "")))
    case B.Kept{w}:
      Wr.put_nat(1n, sp_w_why(w, ""))

def sp_w_close(c: B.Close) -> String:
  match c:
    case B.Closed{p, k}:
      Wr.put_nat(0n, sp_w_acct(p, sp_w_acct(k, "")))
    case B.Busy{}:
      Wr.put_nat(1n, "")

def sp_w_reply(q: FBg.Req) -> String:
  match q:
    case FBg.QReserve{+u, +p, +id, +now, +base, +keep, +step, +want, less, a}:
      sp_w_grant(B.reserve(u, p, id, now, base, keep, step, want, less, a))
    case FBg.QSettle{+id, +act, a}:
      sp_w_acct(B.settle(id, act, a), "")
    case FBg.QCarve{p, +now, +want, base, a}:
      sp_w_carve(B.carve(p, now, want, base, a))
    case FBg.QClose{c, p}:
      sp_w_close(B.close(c, p))
    case FBg.QFund{+n, a}:
      sp_w_acct(B.fund(n, a), "")

def sp_fit_amt(x: B.Amt) -> Bool:
  match x:
    case B.Amt{c, k, n, r}:
      Bool.and(LawsBase.wire_fits(c), Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(r))))

def sp_fit_ask(x: B.Ask) -> Bool:
  match x:
    case B.Ask{a, m}:
      Bool.and(sp_fit_amt(a), LawsBase.wire_fits(m))

def sp_fit_asks(xs: List<&2, B.Ask>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, t}:
      Bool.and(sp_fit_ask(x), sp_fit_asks(t))

def sp_fit_holds(hs: List<&2, B.Hold>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, t}:
      match h:
        case B.Hold{i, x}:
          Bool.and(LawsBase.wire_fits(i), Bool.and(sp_fit_amt(x), sp_fit_holds(t)))

def sp_fit_acct(a: B.Acct) -> Bool:
  match a:
    case B.Acct{f, s, l, o, +h, u}:
      Bool.and(sp_fit_amt(f), Bool.and(sp_fit_amt(s), Bool.and(sp_fit_amt(l), Bool.and(sp_fit_amt(o), Bool.and(LawsBase.wire_fits(List.length(&2, B.Hold, h)), Bool.and(sp_fit_holds(h), LawsBase.wire_fits(u)))))))

def sp_fit_req(q: FBg.Req) -> Bool:
  match q:
    case FBg.QReserve{u, p, id, now, base, keep, step, want, +less, a}:
      Bool.and(LawsBase.wire_fits(id), Bool.and(LawsBase.wire_fits(now), Bool.and(sp_fit_ask(base), Bool.and(sp_fit_ask(keep), Bool.and(sp_fit_ask(step), Bool.and(sp_fit_ask(want), Bool.and(LawsBase.wire_fits(List.length(&2, B.Ask, less)), Bool.and(sp_fit_asks(less), sp_fit_acct(a)))))))))
    case FBg.QSettle{id, act, a}:
      Bool.and(LawsBase.wire_fits(id), Bool.and(sp_fit_amt(act), sp_fit_acct(a)))
    case FBg.QCarve{p, now, want, base, a}:
      Bool.and(LawsBase.wire_fits(now), Bool.and(sp_fit_ask(want), Bool.and(sp_fit_ask(base), sp_fit_acct(a))))
    case FBg.QClose{c, p}:
      Bool.and(sp_fit_acct(c), sp_fit_acct(p))
    case FBg.QFund{n, a}:
      Bool.and(sp_fit_ask(n), sp_fit_acct(a))

law budget_grant_within:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for +d: B.Dim
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  {Nat.add(S.at(d, S.free(a2)), S.at(d, S.amt(c))) == S.at(d, S.free(a)) : Nat} &
  {S.fits_in(use, base, keep, c, S.free(a), d) == True{} : Bool}

law budget_grant_on_time:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  {S.on_time(use, base, keep, c, now, S.until(a)) == True{} : Bool} &
  {S.until(a2) == S.until(a) : Nat}

law budget_grant_holds:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  {S.holds(a2) == B.Hold{id, S.amt(c)} <> S.holds(a) : List<&2, B.Hold>} &
  {S.spent(a2) == S.spent(a) : B.Amt} &
  {S.lent(a2) == S.lent(a) : B.Amt} &
  {S.over(a2) == S.over(a) : B.Amt}

law budget_grant_first:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  {S.nth(i, want <> less) == Some{c} : Maybe<&2, B.Ask>} &
  {S.none_fit(use, base, keep, S.before(i, want <> less), S.free(a), now, S.until(a)) == True{} : Bool}

law budget_grant_when_fits:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for ok: {S.allows(p, use) == True{} : Bool}
  for fresh: {S.has(id, S.holds(a)) == False{} : Bool}
  for some: {S.none_fit(use, base, keep, want <> less, S.free(a), now, S.until(a)) == False{} : Bool}
  {S.granted(B.reserve(use, p, id, now, base, keep, step, want, less, a)) == True{} : Bool}

law budget_refuse_short:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +d: B.Dim
  for +p2: B.Phase
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Refused{B.Short{d}, p2} : B.Grant}
  {S.none_fit(use, base, keep, want <> less, S.free(a), now, S.until(a)) == True{} : Bool} &
  {S.short_in(use, base, keep, S.last(less, want), S.free(a), now, S.until(a), d) == True{} : Bool} &
  {p2 == S.after(use, p) : B.Phase}

law budget_refuse_stopped:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for no: {S.allows(p, use) == False{} : Bool}
  {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Refused{B.Stopped{}, p} : B.Grant}

law budget_refuse_held:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for ok: {S.allows(p, use) == True{} : Bool}
  for dup: {S.has(id, S.holds(a)) == True{} : Bool}
  {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Refused{B.Held{}, p} : B.Grant}

law budget_refuse_when_none_fits:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for ok: {S.allows(p, use) == True{} : Bool}
  for fresh: {S.has(id, S.holds(a)) == False{} : Bool}
  for none: {S.none_fit(use, base, keep, want <> less, S.free(a), now, S.until(a)) == True{} : Bool}
  {S.short_to(B.reserve(use, p, id, now, base, keep, step, want, less, a)) == Some{S.after(use, p)} : Maybe<&2, B.Phase>}

law budget_side_refused_keeps_phase:
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +w: B.Why
  for +p2: B.Phase
  for g: {B.reserve(B.Side{}, p, id, now, base, keep, step, want, less, a) == B.Refused{w, p2} : B.Grant}
  {p2 == p : B.Phase}

law budget_low_by_steps:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +lo: Bool
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, lo} : B.Grant}
  {lo == Bool.not(S.fits(use, base, keep, S.plus(step, step), S.free(a), now, S.until(a))) : Bool}

law budget_low_by_spend:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +want2: B.Ask
  for +less2: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +lo: Bool
  for +i2: Nat
  for +c2: B.Ask
  for +a3: B.Acct
  for +lo2: Bool
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, lo} : B.Grant}
  for g2: {B.reserve(use, p, id, now, base, keep, step, want2, less2, a) == B.Granted{i2, c2, a3, lo2} : B.Grant}
  {lo == lo2 : Bool}

law budget_low_steps_example:
  {[FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,1,1,0,0,10,16,16,1,1,50,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,0,0,0,0,0,16,16,1,1,50,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,9,1,1,1,10,16,16,1,1,50,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,")] == ["0,0,16,16,1,1,50,4,4,19,19,0,0,0,0,0,0,0,0,0,0,0,0,1,7,16,16,1,1,1000,F", "0,0,16,16,1,1,50,4,4,19,19,0,0,0,0,0,0,0,0,0,0,0,0,1,7,16,16,1,1,1000,F", "0,0,16,16,1,1,50,4,4,19,19,0,0,0,0,0,0,0,0,0,0,0,0,1,7,16,16,1,1,1000,T"] : List<&2, String>}

law budget_not_low_funds_next:
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +act: B.Amt
  for +p2: B.Phase
  for +id2: Nat
  for +now2: Nat
  for +step2: B.Ask
  for +want2: B.Ask
  for +less2: List<&2, B.Ask>
  for g: {B.reserve(B.Work{}, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, False{}} : B.Grant}
  for spent: {S.le(B.Ask{act, 0n}, step) == True{} : Bool}
  for ok: {S.allows(p2, B.Work{}) == True{} : Bool}
  for fresh: {S.has(id2, S.holds(B.settle(id, act, a2))) == False{} : Bool}
  for soon: {Nat.is_le(now2, Nat.add(now, S.ms(step))) == True{} : Bool}
  for small: {S.le(S.last(less2, want2), step) == True{} : Bool}
  {S.granted(B.reserve(B.Work{}, p2, id2, now2, base, keep, step2, want2, less2, B.settle(id, act, a2))) == True{} : Bool}

law budget_final_reserve_kept:
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for +f: B.Ask
  for +p2: B.Phase
  for +id2: Nat
  for +now2: Nat
  for +k2: B.Ask
  for +s2: B.Ask
  for g: {B.reserve(B.Work{}, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  for within: {S.le(f, keep) == True{} : Bool}
  for ok: {S.allows(p2, B.Final{}) == True{} : Bool}
  for fresh: {S.has(id2, S.holds(a2)) == False{} : Bool}
  for soon: {Nat.is_le(now2, Nat.add(now, S.ms(c))) == True{} : Bool}
  {S.granted(B.reserve(B.Final{}, p2, id2, now2, base, k2, s2, f, Nil{}, a2)) == True{} : Bool}

law budget_side_final_reserve_kept:
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for +f: B.Ask
  for +p2: B.Phase
  for +id2: Nat
  for +now2: Nat
  for +k2: B.Ask
  for +s2: B.Ask
  for g: {B.reserve(B.Side{}, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  for within: {S.le(f, keep) == True{} : Bool}
  for ok: {S.allows(p2, B.Final{}) == True{} : Bool}
  for fresh: {S.has(id2, S.holds(a2)) == False{} : Bool}
  for soon: {Nat.is_le(now2, Nat.add(now, S.ms(c))) == True{} : Bool}
  {S.granted(B.reserve(B.Final{}, p2, id2, now2, base, k2, s2, f, Nil{}, a2)) == True{} : Bool}

law budget_base_kept:
  for +use: B.Use
  for +p: B.Phase
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +a: B.Acct
  for +i: Nat
  for +c: B.Ask
  for +a2: B.Acct
  for +t: Bool
  for +f: B.Ask
  for +p2: B.Phase
  for +id2: Nat
  for +now2: Nat
  for +k2: B.Ask
  for +s2: B.Ask
  for g: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == B.Granted{i, c, a2, t} : B.Grant}
  for within: {S.le(f, base) == True{} : Bool}
  for ok: {S.allows(p2, B.Final{}) == True{} : Bool}
  for fresh: {S.has(id2, S.holds(a2)) == False{} : Bool}
  for ontime: {Nat.is_le(Nat.add(now2, S.ms(f)), S.until(a)) == True{} : Bool}
  {S.granted(B.reserve(B.Final{}, p2, id2, now2, S.nothing(), k2, s2, f, Nil{}, a2)) == True{} : Bool}

law budget_settle_unknown_inert:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for miss: {S.has(id, S.holds(a)) == False{} : Bool}
  {B.settle(id, act, a) == a : B.Acct}

law budget_settle_once:
  for +id: Nat
  for +act: B.Amt
  for +again: B.Amt
  for +a: B.Acct
  {B.settle(id, again, B.settle(id, act, a)) == B.settle(id, act, a) : B.Acct}

law budget_settle_conserves:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +d: B.Dim
  {Nat.add(S.net(d, B.settle(id, act, a)), S.at(d, S.over(a))) == Nat.add(S.net(d, a), S.at(d, S.over(B.settle(id, act, a)))) : Nat}

law budget_settle_charges:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +d: B.Dim
  for open: {S.has(id, S.holds(a)) == True{} : Bool}
  {S.at(d, S.spent(B.settle(id, act, a))) == Nat.add(S.at(d, S.spent(a)), S.at(d, act)) : Nat} &
  {S.has(id, S.holds(B.settle(id, act, a))) == False{} : Bool} &
  {S.lent(B.settle(id, act, a)) == S.lent(a) : B.Amt} &
  {S.until(B.settle(id, act, a)) == S.until(a) : Nat}

law budget_settle_keeps_others:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +j: Nat
  for +d: B.Dim
  for other: {Nat.is_eq(j, id) == False{} : Bool}
  {S.held_of(j, d, S.holds(B.settle(id, act, a))) == S.held_of(j, d, S.holds(a)) : Nat}

law budget_settle_within:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +d: B.Dim
  for open: {S.has(id, S.holds(a)) == True{} : Bool}
  for within: {Nat.is_le(S.at(d, act), S.held_of(id, d, S.holds(a))) == True{} : Bool}
  {S.at(d, S.over(B.settle(id, act, a))) == S.at(d, S.over(a)) : Nat} &
  {Nat.add(S.at(d, S.free(B.settle(id, act, a))), S.at(d, act)) == Nat.add(S.at(d, S.free(a)), S.held_of(id, d, S.holds(a))) : Nat}

law budget_settle_overrun_from_free:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +d: B.Dim
  for open: {S.has(id, S.holds(a)) == True{} : Bool}
  {S.at(d, S.free(B.settle(id, act, a))) == Nat.sub(Nat.add(S.at(d, S.free(a)), S.held_of(id, d, S.holds(a))), S.at(d, act)) : Nat} &
  {S.at(d, S.over(B.settle(id, act, a))) == Nat.add(S.at(d, S.over(a)), Nat.sub(S.at(d, act), Nat.add(S.at(d, S.free(a)), S.held_of(id, d, S.holds(a))))) : Nat}

law budget_settle_keeps_other_ids:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +j: Nat
  for other: {Nat.is_eq(j, id) == False{} : Bool}
  {S.has(j, S.holds(B.settle(id, act, a))) == S.has(j, S.holds(a)) : Bool}

law budget_settle_keeps_hold_list:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +xs: List<&2, B.Hold>
  for +x: B.Amt
  for +ys: List<&2, B.Hold>
  for split: {S.holds(a) == List.append(&2, B.Hold, xs, B.Hold{id, x} <> ys) : List<&2, B.Hold>}
  for before: {S.has(id, xs) == False{} : Bool}
  for after: {S.has(id, ys) == False{} : Bool}
  {S.holds(B.settle(id, act, a)) == List.append(&2, B.Hold, xs, ys) : List<&2, B.Hold>}

law budget_recover_charges_in_full:
  for +id: Nat
  for +act: B.Amt
  for +a: B.Acct
  for +d: B.Dim
  for open: {S.has(id, S.holds(a)) == True{} : Bool}
  for full: {S.at(d, act) == S.held_of(id, d, S.holds(a)) : Nat}
  {S.at(d, S.spent(B.settle(id, act, a))) == Nat.add(S.at(d, S.spent(a)), S.held_of(id, d, S.holds(a))) : Nat} &
  {S.at(d, S.free(B.settle(id, act, a))) == S.at(d, S.free(a)) : Nat} &
  {S.at(d, S.over(B.settle(id, act, a))) == S.at(d, S.over(a)) : Nat}

law budget_carve_moves:
  for +ph: B.Phase
  for +now: Nat
  for +want: B.Ask
  for +base: B.Ask
  for +a: B.Acct
  for +p: B.Acct
  for +c: B.Acct
  for +d: B.Dim
  for g: {B.carve(ph, now, want, base, a) == B.Carved{p, c} : B.Carve}
  {Nat.add(S.at(d, S.free(p)), S.at(d, S.amt(want))) == S.at(d, S.free(a)) : Nat} &
  {S.at(d, S.lent(p)) == Nat.add(S.at(d, S.lent(a)), S.at(d, S.amt(want))) : Nat} &
  {Nat.is_le(S.at(d, S.amt(base)), S.at(d, S.free(p))) == True{} : Bool} &
  {S.spent(p) == S.spent(a) : B.Amt} &
  {S.over(p) == S.over(a) : B.Amt} &
  {S.holds(p) == S.holds(a) : List<&2, B.Hold>} &
  {S.until(p) == S.until(a) : Nat} &
  {c == B.Acct{S.amt(want), B.Amt{0n, 0n, 0n, 0n}, B.Amt{0n, 0n, 0n, 0n}, B.Amt{0n, 0n, 0n, 0n}, Nil{}, Nat.add(now, S.ms(want))} : B.Acct} &
  {Nat.is_le(Nat.add(Nat.add(now, S.ms(want)), S.ms(base)), S.until(a)) == True{} : Bool}

law budget_carve_iff:
  for +ph: B.Phase
  for +now: Nat
  for +want: B.Ask
  for +base: B.Ask
  for +a: B.Acct
  {S.carved(B.carve(ph, now, want, base, a)) == Bool.and(S.working(ph), S.fits(B.Final{}, base, S.nothing(), want, S.free(a), now, S.until(a))) : Bool}

law budget_carve_kept_why:
  for +now: Nat
  for +want: B.Ask
  for +base: B.Ask
  for +a: B.Acct
  {B.carve(B.WrapUp{}, now, want, base, a) == B.Kept{B.Stopped{}} : B.Carve} &
  {B.carve(B.Exhausted{}, now, want, base, a) == B.Kept{B.Stopped{}} : B.Carve} &
  {Bool.or(S.fits(B.Final{}, base, S.nothing(), want, S.free(a), now, S.until(a)), S.kept_short(B.carve(B.Working{}, now, want, base, a))) == True{} : Bool}

law budget_carve_kept_short:
  for +now: Nat
  for +want: B.Ask
  for +base: B.Ask
  for +a: B.Acct
  for +d: B.Dim
  for g: {B.carve(B.Working{}, now, want, base, a) == B.Kept{B.Short{d}} : B.Carve}
  {S.short_in(B.Final{}, base, S.nothing(), want, S.free(a), now, S.until(a), d) == True{} : Bool}

law budget_close_returns:
  for +c: B.Acct
  for +p: B.Acct
  for +p2: B.Acct
  for +c2: B.Acct
  for +d: B.Dim
  for g: {B.close(c, p) == B.Closed{p2, c2} : B.Close}
  for clean: {S.at(d, S.over(c)) == 0n : Nat}
  {S.at(d, S.free(p2)) == Nat.add(S.at(d, S.free(p)), S.at(d, S.free(c))) : Nat} &
  {S.at(d, S.spent(p2)) == Nat.add(S.at(d, S.spent(p)), S.at(d, S.spent(c))) : Nat} &
  {S.at(d, S.lent(p2)) == Nat.sub(S.at(d, S.lent(p)), Nat.add(S.at(d, S.free(c)), S.at(d, S.spent(c)))) : Nat} &
  {S.at(d, S.over(p2)) == S.at(d, S.over(p)) : Nat} &
  {S.holds(p2) == S.holds(p) : List<&2, B.Hold>} &
  {S.until(p2) == S.until(p) : Nat} &
  {c2 == S.empty() : B.Acct}

law budget_close_iff:
  for +c: B.Acct
  for +p: B.Acct
  {S.closed(B.close(c, p)) == S.idle(c) : Bool}

law budget_close_conserves:
  for +c: B.Acct
  for +p: B.Acct
  for +p2: B.Acct
  for +c2: B.Acct
  for +d: B.Dim
  for g: {B.close(c, p) == B.Closed{p2, c2} : B.Close}
  for funded: {Nat.is_le(S.at(d, S.over(c)), Nat.add(S.at(d, S.free(c)), S.at(d, S.spent(c)))) == True{} : Bool}
  for ours: {Nat.is_le(Nat.sub(Nat.add(S.at(d, S.free(c)), S.at(d, S.spent(c))), S.at(d, S.over(c))), S.at(d, S.lent(p))) == True{} : Bool}
  {Nat.add(S.net(d, p2), S.at(d, S.over(p))) == Nat.add(S.net(d, p), S.at(d, S.over(p2))) : Nat}

law budget_close_takes_overrun:
  for +c: B.Acct
  for +p: B.Acct
  for +p2: B.Acct
  for +c2: B.Acct
  for +d: B.Dim
  for g: {B.close(c, p) == B.Closed{p2, c2} : B.Close}
  {S.at(d, S.free(p2)) == Nat.sub(Nat.add(S.at(d, S.free(p)), S.at(d, S.free(c))), S.at(d, S.over(c))) : Nat} &
  {S.at(d, S.over(p2)) == Nat.add(S.at(d, S.over(p)), Nat.sub(S.at(d, S.over(c)), Nat.add(S.at(d, S.free(p)), S.at(d, S.free(c))))) : Nat} &
  {S.at(d, S.spent(p2)) == Nat.add(S.at(d, S.spent(p)), S.at(d, S.spent(c))) : Nat} &
  {S.holds(p2) == S.holds(p) : List<&2, B.Hold>} &
  {S.until(p2) == S.until(p) : Nat} &
  {c2 == S.empty() : B.Acct}

law budget_carve_close_round_trip:
  for +ph: B.Phase
  for +now: Nat
  for +want: B.Ask
  for +base: B.Ask
  for +a: B.Acct
  for +p: B.Acct
  for +c: B.Acct
  for g: {B.carve(ph, now, want, base, a) == B.Carved{p, c} : B.Carve}
  {B.close(c, p) == B.Closed{a, S.empty()} : B.Close}

law budget_fund_conserves:
  for +n: B.Ask
  for +a: B.Acct
  for +d: B.Dim
  {Nat.add(S.net(d, B.fund(n, a)), S.at(d, S.over(a))) == Nat.add(Nat.add(S.net(d, a), S.at(d, S.amt(n))), S.at(d, S.over(B.fund(n, a)))) : Nat} &
  {S.until(B.fund(n, a)) == Nat.add(S.until(a), S.ms(n)) : Nat} &
  {S.spent(B.fund(n, a)) == S.spent(a) : B.Amt} &
  {S.lent(B.fund(n, a)) == S.lent(a) : B.Amt} &
  {S.holds(B.fund(n, a)) == S.holds(a) : List<&2, B.Hold>}

law budget_fund_repays_first:
  for +n: B.Ask
  for +a: B.Acct
  for +d: B.Dim
  {S.at(d, S.over(B.fund(n, a))) == Nat.sub(S.at(d, S.over(a)), S.at(d, S.amt(n))) : Nat} &
  {S.at(d, S.free(B.fund(n, a))) == Nat.add(S.at(d, S.free(a)), Nat.sub(S.at(d, S.amt(n)), S.at(d, S.over(a)))) : Nat}

law budget_fund_resumes:
  for +id: Nat
  for +now: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +step: B.Ask
  for +c: B.Ask
  for +a: B.Acct
  for fresh: {S.has(id, S.holds(a)) == False{} : Bool}
  {S.granted(B.reserve(B.Work{}, B.Working{}, id, now, base, keep, step, c, Nil{}, B.fund(B.Ask{S.amt(S.plus(S.plus(S.plus(c, base), keep), B.Ask{S.over(a), 0n})), Nat.sub(Nat.add(now, S.ms(S.plus(S.plus(c, base), keep))), S.until(a))}, a))) == True{} : Bool}

law budget_entry_answers:
  for +q: FBg.Req
  for fit: {sp_fit_req(q) == True{} : Bool}
  {FBg.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

def sp_settle_available(+d: B.Dim, id: Nat, +a: B.Acct) -> Nat:
  Nat.add(S.at(d, S.free(a)), S.held_of(id, d, S.holds(a)))

def sp_settle_free(+d: B.Dim, id: Nat, act: B.Amt, a: B.Acct) -> Nat:
  Nat.sub(sp_settle_available(d, id, a), S.at(d, act))

def sp_settle_spent(+d: B.Dim, act: B.Amt, a: B.Acct) -> Nat:
  Nat.add(S.at(d, S.spent(a)), S.at(d, act))

def sp_settle_over(+d: B.Dim, id: Nat, act: B.Amt, +a: B.Acct) -> Nat:
  Nat.add(S.at(d, S.over(a)), Nat.sub(S.at(d, act), sp_settle_available(d, id, a)))

def sp_settle_balances(+id: Nat, +act: B.Amt, +a: B.Acct, rest: List<&2, B.Hold>) -> B.Acct:
  f = {B.Amt{sp_settle_free(B.Cost{}, id, act, a), sp_settle_free(B.Tok{}, id, act, a), sp_settle_free(B.Calls{}, id, act, a), sp_settle_free(B.Reqs{}, id, act, a)} : B.Amt}
  s = {B.Amt{sp_settle_spent(B.Cost{}, act, a), sp_settle_spent(B.Tok{}, act, a), sp_settle_spent(B.Calls{}, act, a), sp_settle_spent(B.Reqs{}, act, a)} : B.Amt}
  o = {B.Amt{sp_settle_over(B.Cost{}, id, act, a), sp_settle_over(B.Tok{}, id, act, a), sp_settle_over(B.Calls{}, id, act, a), sp_settle_over(B.Reqs{}, id, act, a)} : B.Amt}
  B.Acct{f, s, S.lent(a), o, rest, S.until(a)}

law budget_entry_settle_retry_exact:
  for +id: Nat
  for +act: B.Amt
  for +again: B.Amt
  for +a: B.Acct
  for +xs: List<&2, B.Hold>
  for +x: B.Amt
  for +ys: List<&2, B.Hold>
  for +d: B.Dim
  for split: {S.holds(a) == List.append(&2, B.Hold, xs, B.Hold{id, x} <> ys) : List<&2, B.Hold>}
  for before: {S.has(id, xs) == False{} : Bool}
  for after: {S.has(id, ys) == False{} : Bool}
  for fit: {sp_fit_req(FBg.QSettle{id, act, a}) == True{} : Bool}
  for retry: {sp_fit_amt(again) == True{} : Bool}
  for room: {sp_fit_acct(sp_settle_balances(id, act, a, List.append(&2, B.Hold, xs, ys))) == True{} : Bool}
  exs out: B.Acct
  {FBg.get_acct(FBg.ffi(sp_w_req(FBg.QSettle{id, act, a}, ""))) == Wr.Got{out, ""} : Wr.Dec<B.Acct>} &
  {out == sp_settle_balances(id, act, a, List.append(&2, B.Hold, xs, ys)) : B.Acct} &
  {Nat.add(S.net(d, out), S.at(d, S.over(a))) == Nat.add(S.net(d, a), S.at(d, S.over(out))) : Nat} &
  {FBg.ffi(sp_w_req(FBg.QSettle{id, again, out}, "")) == FBg.ffi(sp_w_req(FBg.QSettle{id, act, a}, "")) : String}

law budget_entry_left_over:
  for +q: FBg.Req
  for +ch: Char
  for +t: String
  for fit: {sp_fit_req(q) == True{} : Bool}
  {FBg.ffi(sp_w_req(q, SCon{ch, t})) == Wr.err("budget: malformed request") : String}

law budget_entry_malformed_exact:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FBg.ffi(s)) == True{} : Bool}
  {FBg.ffi(s) == Wr.err("budget: malformed request") : String}

law budget_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FBg.ffi(s)) == False{} : Bool}
  exs q: FBg.Req
  {s == sp_w_req(q, "") : String} & {sp_fit_req(q) == True{} : Bool}

law budget_entry_unknown_tag:
  for +u: B.Use
  for +m: Nat
  for +n: Nat
  for +rest: String
  for fm: {LawsBase.wire_fits(5n+m) == True{} : Bool}
  for +fn: {LawsBase.wire_fits(3n+n) == True{} : Bool}
  {FBg.ffi(Wr.put_nat(5n+m, rest)) == Wr.err("budget: malformed request") : String} &
  {FBg.ffi(Wr.put_nat(0n, Wr.put_nat(3n+n, rest))) == Wr.err("budget: malformed request") : String} &
  {FBg.ffi(Wr.put_nat(0n, Wr.put_nat(sp_use_tag(u), Wr.put_nat(3n+n, rest)))) == Wr.err("budget: malformed request") : String} &
  {FBg.ffi(Wr.put_nat(2n, Wr.put_nat(3n+n, rest))) == Wr.err("budget: malformed request") : String}

law budget_entry_example:
  {[FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,5,5,1,1,50,5,5,1,1,50,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,5,5,1,1,30,5,5,1,1,50,1,5,5,1,1,30,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,160,"), FBg.ffi("0,0,0,7,100,2,2,0,0,10,2,2,0,1,10,0,0,0,0,0,30,1,1,1,50,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("0,1,1,7,100,0,0,0,0,0,2,2,0,1,10,0,0,0,0,0,1,1,1,1,1,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,100,"), FBg.ffi("0,0,0,7,100,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,1,1,3,1,0,20,20,20,2,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("0,1,2,7,100,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,1,1,1,1,0,20,20,20,20,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,")] == ["0,0,5,5,1,1,50,15,15,19,19,0,0,0,0,0,0,0,0,0,0,0,0,1,7,5,5,1,1,1000,F", "0,1,5,5,1,1,30,15,15,19,19,0,0,0,0,0,0,0,0,0,0,0,0,1,7,5,5,1,1,160,T", "1,0,0,1,", "1,0,2,2,", "1,0,4,1,", "1,2,2,"] : List<&2, String>} &
  {[FBg.ffi("1,7,3,2,1,1,5,5,9,9,0,0,0,0,0,0,0,0,0,0,0,0,1,7,5,5,1,1,1000,"), FBg.ffi("2,0,100,4,4,1,1,200,2,2,0,1,10,10,10,10,10,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,"), FBg.ffi("3,4,4,1,1,0,0,0,0,0,0,0,0,0,0,0,0,0,300,5,5,8,8,0,0,0,0,4,4,1,1,0,0,0,0,0,1000,"), FBg.ffi("4,3,3,3,3,500,0,0,0,0,0,0,0,0,0,0,0,0,1,1,1,1,0,1000,")] == ["7,8,9,9,3,2,1,1,0,0,0,0,0,0,0,0,0,1000,", "0,6,6,9,9,0,0,0,0,4,4,1,1,0,0,0,0,0,1000,4,4,1,1,0,0,0,0,0,0,0,0,0,0,0,0,0,300,", "0,9,9,9,9,0,0,0,0,0,0,0,0,0,0,0,0,0,1000,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,", "2,2,2,2,0,0,0,0,0,0,0,0,0,0,0,0,0,1500,"] : List<&2, String>} &
  {[FBg.ffi("5,"), FBg.ffi("1,"), FBg.ffi("4,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,x")] == [Wr.err("budget: malformed request"), Wr.err("budget: malformed request"), Wr.err("budget: malformed request")] : List<&2, String>}

type BudgetHistory is Data:
  Begin{}
  Reserve{prior: BudgetHistory, use: B.Use, p: B.Phase, id: Nat, now: Nat, base: B.Ask, keep: B.Ask, step: B.Ask, want: B.Ask, less: List<&2, B.Ask>}
  Settle{prior: BudgetHistory, id: Nat, actual: B.Amt}
  Recover{prior: BudgetHistory, id: Nat}

type Receipt is Data:
  Issued{id: Nat, amount: B.Amt}
  Reported{id: Nat, actual: B.Amt}
  Recovered{id: Nat}

type BudgetRun is Data:
  Ran{account: B.Acct, newest: List<&2, Receipt>}

def sp_decision(g: B.Grant, id: Nat, a: B.Acct, rs: List<&2, Receipt>) -> BudgetRun:
  match g:
    case B.Granted{i, c, next, low}:
      Ran{next, Issued{id, S.amt(c)} <> rs}
    case B.Refused{why, p}:
      Ran{a, rs}

def sp_attempt(run: BudgetRun, use: B.Use, p: B.Phase, +id: Nat, now: Nat, base: B.Ask, keep: B.Ask, step: B.Ask, want: B.Ask, less: List<&2, B.Ask>) -> BudgetRun:
  match run:
    case Ran{+a, rs}:
      sp_decision(B.reserve(use, p, id, now, base, keep, step, want, less, a), id, a, rs)

def sp_report(run: BudgetRun, +id: Nat, +actual: B.Amt) -> BudgetRun:
  match run:
    case Ran{a, rs}:
      Ran{B.settle(id, actual, a), Reported{id, actual} <> rs}

def sp_recover(run: BudgetRun, +id: Nat) -> BudgetRun:
  match run:
    case Ran{+a, rs}:
      Ran{B.settle(id, B.owed(id, S.holds(a)), a), Recovered{id} <> rs}

def sp_run(h: BudgetHistory, a: B.Acct) -> BudgetRun:
  match h:
    case Begin{}:
      Ran{a, Nil{}}
    case Reserve{prior, use, p, id, now, base, keep, step, want, less}:
      sp_attempt(sp_run(prior, a), use, p, id, now, base, keep, step, want, less)
    case Settle{prior, id, actual}:
      sp_report(sp_run(prior, a), id, actual)
    case Recover{prior, id}:
      sp_recover(sp_run(prior, a), id)

type Audit is Data:
  Book{free: Nat, charged: Nat, over: Nat, open: List<&2, B.Hold>, fresh: Bool}

def sp_without(hs: List<&2, B.Hold>, +id: Nat) -> List<&2, B.Hold>:
  match hs:
    case Nil{}:
      Nil{}
    case Con{B.Hold{+i, x}, t}:
      +rest = sp_without(t, id)
      Bool.pick(List<&2, B.Hold>, Nat.is_eq(i, id), rest, B.Hold{i, x} <> rest)

def sp_bill(+d: B.Dim, +id: Nat, +actual: Nat, +book: Audit) -> Audit:
  match book:
    case Book{f, s, o, hs, valid}:
      +available = Nat.add(f, S.held_of(id, d, hs))
      Bool.pick(Audit, S.has(id, hs), Book{Nat.sub(available, actual), Nat.add(s, actual), Nat.add(o, Nat.sub(actual, available)), sp_without(hs, id), valid}, book)

def sp_record(r: Receipt, +d: B.Dim, +book: Audit) -> Audit:
  match r:
    case Issued{+id, +x}:
      match book:
        case Book{f, s, o, hs, valid}:
          Book{Nat.sub(f, S.at(d, x)), s, o, B.Hold{id, x} <> hs, Bool.and(Bool.not(S.has(id, hs)), valid)}
    case Reported{id, actual}:
      sp_bill(d, id, S.at(d, actual), book)
    case Recovered{+id}:
      match book:
        case Book{f, s, o, hs, valid}:
          sp_bill(d, id, S.held_of(id, d, hs), book)

def sp_audit(rs: List<&2, Receipt>, +d: B.Dim, +initial: B.Acct) -> Audit:
  match rs:
    case Nil{}:
      Book{S.at(d, S.free(initial)), 0n, S.at(d, S.over(initial)), S.holds(initial), True{}}
    case Con{r, t}:
      sp_record(r, d, sp_audit(t, d, initial))

def sp_accounted(book: Audit, +d: B.Dim, +initial: B.Acct, +out: B.Acct) -> Type:
  match book:
    case Book{free, charged, over, open, fresh}:
      {fresh == True{} : Bool} &
      {S.holds(out) == open : List<&2, B.Hold>} &
      {S.at(d, S.spent(out)) == Nat.add(S.at(d, S.spent(initial)), charged) : Nat} &
      {S.at(d, S.free(out)) == free : Nat} &
      {S.at(d, S.over(out)) == over : Nat} &
      {S.lent(out) == S.lent(initial) : B.Amt} &
      {S.until(out) == S.until(initial) : Nat} &
      {Nat.add(S.net(d, out), S.at(d, S.over(initial))) == Nat.add(S.net(d, initial), S.at(d, S.over(out))) : Nat}

def sp_conserved(run: BudgetRun, +d: B.Dim, +initial: B.Acct) -> Type:
  match run:
    case Ran{out, rs}:
      sp_accounted(sp_audit(rs, d, initial), d, initial, out)

def sp_regranted(rs: List<&2, Receipt>, +id: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case Con{Issued{i, x}, t}:
      Bool.or(Nat.is_eq(i, id), sp_regranted(t, id))
    case Con{Reported{i, x}, t}:
      sp_regranted(t, id)
    case Con{Recovered{i}, t}:
      sp_regranted(t, id)

def sp_retry_inert(run: BudgetRun, +id: Nat, again: B.Amt) -> Type:
  match run:
    case Ran{+out, rs}:
      {sp_regranted(rs, id) == False{} : Bool} -> {B.settle(id, again, out) == out : B.Acct}

law budget_retry_conservation:
  for +h: BudgetHistory
  for +a: B.Acct
  for +d: B.Dim
  for +id: Nat
  for +actual: B.Amt
  for +again: B.Amt
  sp_conserved(sp_run(h, a), d, a) &
  sp_retry_inert(sp_run(h, B.settle(id, actual, a)), id, again)
