import Base
import ../bend/budget.bend as B
import ../bend/budget_share.bend as Bs
import ../bend/ffi_budget_share.bend as FBs
import ../bend/wire.bend as Wr
import ../spec/budget/ledger.bend as S
import ./budget.bend as Budget
import ./base.bend as LawsBase

def ss_room(+d: B.Dim, base: B.Ask, keep: B.Ask, free: B.Amt) -> Nat:
  Nat.sub(S.at(d, free), Nat.add(S.at(d, S.amt(base)), S.at(d, S.amt(keep))))

def ss_share_in(+n: Nat, +d: B.Dim, base: B.Ask, keep: B.Ask, free: B.Amt, c: B.Ask) -> Bool:
  Nat.is_le(S.at(d, S.amt(c)), Nat.div(ss_room(d, base, keep, free), Nat.max(n, 1n)))

def ss_within(+n: Nat, u: B.Use, +base: B.Ask, +keep: B.Ask, +free: B.Amt, +c: B.Ask) -> Bool:
  match u:
    case B.Work{}:
      Bool.and(ss_share_in(n, B.Cost{}, base, keep, free, c), ss_share_in(n, B.Tok{}, base, keep, free, c))
    case B.Final{}:
      True{}
    case B.Side{}:
      Bool.and(ss_share_in(n, B.Cost{}, base, keep, free, c), ss_share_in(n, B.Tok{}, base, keep, free, c))

def ss_ok(+n: Nat, +u: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  Bool.and(S.fits(u, base, keep, c, f, now, until), ss_within(n, u, base, keep, f, c))

def ss_none_ok(+n: Nat, +u: B.Use, +base: B.Ask, +keep: B.Ask, xs: List<&2, B.Ask>, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, t}:
      Bool.and(Bool.not(ss_ok(n, u, base, keep, x, f, now, until)), ss_none_ok(n, u, base, keep, t, f, now, until))

def ss_mok(+n: Nat, +u: B.Use, +base: B.Ask, +keep: B.Ask, m: Maybe<&2, B.Ask>, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      ss_ok(n, u, base, keep, x, f, now, until)

def ss_mfits(+u: B.Use, +base: B.Ask, +keep: B.Ask, m: Maybe<&2, B.Ask>, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      S.fits(u, base, keep, x, f, now, until)

def ss_after(i: Nat, xs: List<&2, B.Ask>) -> List<&2, B.Ask>:
  match i:
    case 0n:
      match xs:
        case Nil{}:
          Nil{}
        case Con{x, t}:
          t
    case 1n+j:
      match xs:
        case Nil{}:
          Nil{}
        case Con{x, t}:
          ss_after(j, t)

def ss_shared(u: B.Use) -> Bool:
  match u:
    case B.Work{}:
      True{}
    case B.Final{}:
      False{}
    case B.Side{}:
      True{}

def ss_offer.of(m: Maybe<&2, B.Ask>, want: B.Ask) -> B.Ask:
  match m:
    case None{}:
      want
    case Some{x}:
      x

def ss_offer(+i: Nat, +want: B.Ask, +less: List<&2, B.Ask>) -> B.Ask:
  ss_offer.of(S.nth(i, want <> less), want)

def ss_holds_offer(g: B.Grant, m: Maybe<&2, B.Ask>) -> Type:
  match g:
    case B.Granted{i, c, a, lo}:
      {m == Some{c} : Maybe<&2, B.Ask>}
    case B.Refused{w, p}:
      Unit

def ss_unshared(n: Nat, u: B.Use) -> Bool:
  match u:
    case B.Work{}:
      Nat.is_eq(n, 1n)
    case B.Final{}:
      True{}
    case B.Side{}:
      Nat.is_eq(n, 1n)

def ss_shift(+k: Nat, g: B.Grant) -> B.Grant:
  match g:
    case B.Granted{i, c, a, lo}:
      B.Granted{Nat.add(i, k), c, a, lo}
    case B.Refused{w, p}:
      B.Refused{w, p}

def sh_w_req(q: FBs.Req, rest: String) -> String:
  match q:
    case FBs.Req{n, u, base, keep, want, less, free, now, until}:
      Wr.put_nat(n, Wr.put_nat(Budget.sp_use_tag(u), Budget.sp_w_ask(base, Budget.sp_w_ask(keep, Budget.sp_w_ask(want, Wr.put_list(~B.Ask, ~Budget.sp_w_ask, less, Budget.sp_w_amt(free, Wr.put_nat(now, Wr.put_nat(until, rest)))))))))

def sh_fit_req(q: FBs.Req) -> Bool:
  match q:
    case FBs.Req{n, u, base, keep, want, +less, free, now, until}:
      Bool.and(LawsBase.wire_fits(n), Bool.and(Budget.sp_fit_ask(base), Bool.and(Budget.sp_fit_ask(keep), Bool.and(Budget.sp_fit_ask(want), Bool.and(LawsBase.wire_fits(List.length(&2, B.Ask, less)), Bool.and(Budget.sp_fit_asks(less), Bool.and(Budget.sp_fit_amt(free), Bool.and(LawsBase.wire_fits(now), LawsBase.wire_fits(until)))))))))

def sh_reply(q: FBs.Req) -> String:
  match q:
    case FBs.Req{n, u, base, keep, want, less, free, now, until}:
      Wr.put_nat(Bs.start(n, u, base, keep, want, less, free, now, until), "")

law budget_share_first_within:
  for +n: Nat
  for +use: B.Use
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for some: {ss_none_ok(n, use, base, keep, want <> less, free, now, until) == False{} : Bool}
  {ss_mok(n, use, base, keep, S.nth(Bs.start(n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool} &
  {ss_none_ok(n, use, base, keep, S.before(Bs.start(n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool}

law budget_share_smallest_fit:
  for +n: Nat
  for +use: B.Use
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for none: {ss_none_ok(n, use, base, keep, want <> less, free, now, until) == True{} : Bool}
  for some: {S.none_fit(use, base, keep, want <> less, free, now, until) == False{} : Bool}
  {ss_mfits(use, base, keep, S.nth(Bs.start(n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool} &
  {S.none_fit(use, base, keep, ss_after(Bs.start(n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool}

law budget_share_none_fits_first:
  for +n: Nat
  for +use: B.Use
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for none: {S.none_fit(use, base, keep, want <> less, free, now, until) == True{} : Bool}
  {Bs.start(n, use, base, keep, want, less, free, now, until) == 0n : Nat}

law budget_share_lone_is_first_fit:
  for +use: B.Use
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for some: {S.none_fit(use, base, keep, want <> less, free, now, until) == False{} : Bool}
  {ss_mfits(use, base, keep, S.nth(Bs.start(1n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool} &
  {S.none_fit(use, base, keep, S.before(Bs.start(1n, use, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool}

law budget_share_final_unshared:
  for +n: Nat
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for some: {S.none_fit(B.Final{}, base, keep, want <> less, free, now, until) == False{} : Bool}
  {ss_mfits(B.Final{}, base, keep, S.nth(Bs.start(n, B.Final{}, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool} &
  {S.none_fit(B.Final{}, base, keep, S.before(Bs.start(n, B.Final{}, base, keep, want, less, free, now, until), want <> less), free, now, until) == True{} : Bool}

law budget_share_leaves_others:
  for +m: Nat
  for +use: B.Use
  for +base: B.Ask
  for +keep: B.Ask
  for +want: B.Ask
  for +less: List<&2, B.Ask>
  for +free: B.Amt
  for +now: Nat
  for +until: Nat
  for +c: B.Ask
  for shared: {ss_shared(use) == True{} : Bool}
  for some: {ss_none_ok(1n+m, use, base, keep, want <> less, free, now, until) == False{} : Bool}
  for at: {S.nth(Bs.start(1n+m, use, base, keep, want, less, free, now, until), want <> less) == Some{c} : Maybe<&2, B.Ask>}
  {Nat.is_le(Nat.mul(m, ss_room(B.Cost{}, base, keep, free)), Nat.mul(1n+m, Nat.sub(ss_room(B.Cost{}, base, keep, free), S.at(B.Cost{}, S.amt(c))))) == True{} : Bool} &
  {Nat.is_le(Nat.mul(m, ss_room(B.Tok{}, base, keep, free)), Nat.mul(1n+m, Nat.sub(ss_room(B.Tok{}, base, keep, free), S.at(B.Tok{}, S.amt(c))))) == True{} : Bool}

law budget_share_refuses_alike:
  for +n: Nat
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
  {S.granted(B.reserve(use, p, id, now, base, keep, step, ss_offer(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want, less), ss_after(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want <> less), a)) == S.granted(B.reserve(use, p, id, now, base, keep, step, want, less, a)) : Bool} &
  ss_holds_offer(B.reserve(use, p, id, now, base, keep, step, ss_offer(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want, less), ss_after(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want <> less), a), S.nth(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want <> less))

law budget_share_never_exceeds:
  for +n: Nat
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
  for +d: B.Dim
  for g: {B.reserve(use, p, id, now, base, keep, step, ss_offer(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want, less), ss_after(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want <> less), a) == B.Granted{i, c, a2, lo} : B.Grant}
  {Nat.add(S.at(d, S.free(a2)), S.at(d, S.amt(c))) == S.at(d, S.free(a)) : Nat} &
  {S.fits_in(use, base, keep, c, S.free(a), d) == True{} : Bool} &
  {S.on_time(use, base, keep, c, now, S.until(a)) == True{} : Bool}

law budget_share_lone_identical:
  for +n: Nat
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
  for plain: {ss_unshared(n, use) == True{} : Bool}
  {ss_shift(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), B.reserve(use, p, id, now, base, keep, step, ss_offer(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want, less), ss_after(Bs.start(n, use, base, keep, want, less, S.free(a), now, S.until(a)), want <> less), a)) == B.reserve(use, p, id, now, base, keep, step, want, less, a) : B.Grant}

law budget_share_example:
  {[Bs.start(4n, B.Work{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(1n, B.Work{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(2n, B.Side{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(20n, B.Work{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(4n, B.Final{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(4n, B.Work{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{1n, 120n, 10n, 10n}, 0n, 1000n), Bs.start(0n, B.Work{}, S.nothing(), B.Ask{B.Amt{2n, 20n, 0n, 0n}, 0n}, B.Ask{B.Amt{8n, 80n, 1n, 1n}, 10n}, [B.Ask{B.Amt{4n, 40n, 1n, 1n}, 10n}, B.Ask{B.Amt{2n, 20n, 1n, 1n}, 10n}, B.Ask{B.Amt{1n, 10n, 1n, 1n}, 10n}], B.Amt{12n, 120n, 10n, 10n}, 0n, 1000n)] == [2n, 0n, 1n, 3n, 0n, 0n, 0n] : List<&2, Nat>}

law budget_share_entry_answers:
  for +q: FBs.Req
  for fit: {sh_fit_req(q) == True{} : Bool}
  {FBs.ffi(sh_w_req(q, "")) == sh_reply(q) : String}

law budget_share_entry_reads:
  for +q: FBs.Req
  for +rest: String
  for fit: {sh_fit_req(q) == True{} : Bool}
  {FBs.get_req(sh_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FBs.Req>}

law budget_share_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FBs.ffi(s)) == False{} : Bool}
  exs q: FBs.Req
  {s == sh_w_req(q, "") : String} & {sh_fit_req(q) == True{} : Bool}

law budget_share_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FBs.ffi(s)) == True{} : Bool}
  {FBs.ffi(s) == Wr.err("budget_share: malformed request") : String}

law budget_share_entry_example:
  {[FBs.ffi("4,0,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,3,4,40,1,1,10,2,20,1,1,10,1,10,1,1,10,12,120,10,10,0,1000,"), FBs.ffi("1,0,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,3,4,40,1,1,10,2,20,1,1,10,1,10,1,1,10,12,120,10,10,0,1000,"), FBs.ffi("4,1,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,3,4,40,1,1,10,2,20,1,1,10,1,10,1,1,10,12,120,10,10,0,1000,"), FBs.ffi("4,3,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,0,12,120,10,10,0,1000,"), FBs.ffi("4,0,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,2,4,40,1,1,10,12,120,10,10,0,1000,"), FBs.ffi("4,0,0,0,0,0,0,2,20,0,0,0,8,80,1,1,10,0,12,120,10,10,0,1000,0,")] == ["2,", "0,", "0,", Wr.err("budget_share: malformed request"), Wr.err("budget_share: malformed request"), Wr.err("budget_share: malformed request")] : List<&2, String>}
