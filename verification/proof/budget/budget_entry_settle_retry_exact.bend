import Base
import ../../laws/budget.bend as Budget
import ../../laws/base.bend as LawsBase
import ../../bend/budget.bend as B
import ../../bend/ffi_budget.bend as FBg
import ../../bend/wire.bend as Wr
import ../../spec/budget/ledger.bend as S
import ./base/entry.bend as BE
import ./base/tree.bend as BT
import ./budget_settle_keeps_hold_list.bend as Keep
import ./budget_settle_charges.bend as Charges
import ./budget_settle_overrun_from_free.bend as Overrun
import ./budget_settle_conserves.bend as Conserves
import ./budget_settle_once.bend as Once
import ./budget_entry_answers.bend as Answers

def bsr.amount(x: B.Amt, y: B.Amt, cost: {S.at(B.Cost{}, x) == S.at(B.Cost{}, y) : Nat}, tok: {S.at(B.Tok{}, x) == S.at(B.Tok{}, y) : Nat}, calls: {S.at(B.Calls{}, x) == S.at(B.Calls{}, y) : Nat}, reqs: {S.at(B.Reqs{}, x) == S.at(B.Reqs{}, y) : Nat}) -> {x == y : B.Amt}:
  match x y:
    case B.Amt{c, k, n, r} B.Amt{c2, k2, n2, r2}:
      BT.bt.amt_eq(c, c2, k, k2, n, n2, r, r2, cost, tok, calls, reqs)

def bsr.account(a: B.Acct, b: B.Acct, free: {S.free(a) == S.free(b) : B.Amt}, spent: {S.spent(a) == S.spent(b) : B.Amt}, lent: {S.lent(a) == S.lent(b) : B.Amt}, over: {S.over(a) == S.over(b) : B.Amt}, holds: {S.holds(a) == S.holds(b) : List<&2, B.Hold>}, until: {S.until(a) == S.until(b) : Nat}) -> {a == b : B.Acct}:
  match a b:
    case B.Acct{f, s, l, o, h, u} B.Acct{f2, s2, l2, o2, h2, u2}:
      %free : {B.Acct{f, s, l, o, h, u} == B.Acct{_, s2, l2, o2, h2, u2} : B.Acct}
      %spent : {B.Acct{f, s, l, o, h, u} == B.Acct{f, _, l2, o2, h2, u2} : B.Acct}
      %lent : {B.Acct{f, s, l, o, h, u} == B.Acct{f, s, _, o2, h2, u2} : B.Acct}
      %over : {B.Acct{f, s, l, o, h, u} == B.Acct{f, s, l, _, h2, u2} : B.Acct}
      %holds : {B.Acct{f, s, l, o, h, u} == B.Acct{f, s, l, o, _, u2} : B.Acct}
      %until : {B.Acct{f, s, l, o, h, u} == B.Acct{f, s, l, o, h, _} : B.Acct}
      {==}

def bsr.Part(+d: B.Dim, id: Nat, +out: B.Acct, +expected: B.Acct) -> Type:
  ({S.at(d, S.spent(out)) == S.at(d, S.spent(expected)) : Nat} & {S.has(id, S.holds(out)) == False{} : Bool} & {S.lent(out) == S.lent(expected) : B.Amt} & {S.until(out) == S.until(expected) : Nat}) &
  ({S.at(d, S.free(out)) == S.at(d, S.free(expected)) : Nat} & {S.at(d, S.over(out)) == S.at(d, S.over(expected)) : Nat})

def bsr.balances(-id: Nat, +out: B.Acct, +expected: B.Acct, held: {S.holds(out) == S.holds(expected) : List<&2, B.Hold>}, cost: bsr.Part(B.Cost{}, id, out, expected), tok: bsr.Part(B.Tok{}, id, out, expected), calls: bsr.Part(B.Calls{}, id, out, expected), reqs: bsr.Part(B.Reqs{}, id, out, expected)) -> {out == expected : B.Acct}:
  ((sc, (gone, (lent, until))), (fc, oc)) = cost
  ((sk, restk), (fk, ok)) = tok
  ((sn, restn), (fn, on)) = calls
  ((sr, restr), (fr, orr)) = reqs
  free = bsr.amount(S.free(out), S.free(expected), fc, fk, fn, fr)
  spent = bsr.amount(S.spent(out), S.spent(expected), sc, sk, sn, sr)
  over = bsr.amount(S.over(out), S.over(expected), oc, ok, on, orr)
  bsr.account(out, expected, free, spent, lent, over, held, until)

def bsr.retry_fit(-id: Nat, -again: B.Amt, -out: B.Acct, fi: {LawsBase.wire_fits(id) == True{} : Bool}, fx: {Budget.sp_fit_amt(again) == True{} : Bool}, fa: {Budget.sp_fit_acct(out) == True{} : Bool}) -> {Budget.sp_fit_req(FBg.QSettle{id, again, out}) == True{} : Bool}:
  %Equal.sym(Bool, LawsBase.wire_fits(id), True{}, fi) : {Bool.and(_, Bool.and(Budget.sp_fit_amt(again), Budget.sp_fit_acct(out))) == True{} : Bool}
  %Equal.sym(Bool, Budget.sp_fit_amt(again), True{}, fx) : {Bool.and(_, Budget.sp_fit_acct(out)) == True{} : Bool}
  fa

def bsr.decode(+out: B.Acct, -s: String, fit: {Budget.sp_fit_acct(out) == True{} : Bool}, answer: {s == Budget.sp_w_acct(out, "") : String}) -> {FBg.get_acct(s) == Wr.Got{out, ""} : Wr.Dec<B.Acct>}:
  %Equal.sym(String, s, Budget.sp_w_acct(out, ""), answer) : {FBg.get_acct(_) == Wr.Got{out, ""} : Wr.Dec<B.Acct>}
  Equal.sym(Wr.Dec<B.Acct>, Wr.Got{out, ""}, FBg.get_acct(Budget.sp_w_acct(out, "")), BE.be.acct(out, "", fit))

def bsr.retry(+id: Nat, +act: B.Amt, +again: B.Amt, +a: B.Acct, fit: {Budget.sp_fit_req(FBg.QSettle{id, again, B.settle(id, act, a)}) == True{} : Bool}) -> {FBg.ffi(Budget.sp_w_req(FBg.QSettle{id, again, B.settle(id, act, a)}, "")) == Budget.sp_w_acct(B.settle(id, act, a), "") : String}:
  +out = B.settle(id, act, a)
  %Budget.budget_settle_once(id, act, again, a) : {FBg.ffi(Budget.sp_w_req(FBg.QSettle{id, again, out}, "")) == Budget.sp_w_acct(_, "") : String}
  Budget.budget_entry_answers(FBg.QSettle{id, again, out}, fit)

def Budget.budget_entry_settle_retry_exact(id, act, again, a, xs, x, ys, d, split, before, after, fit, retry, room):
  +e = split
  +h = fit
  +out = B.settle(id, act, a)
  +expected = Budget.sp_settle_balances(id, act, a, List.append(&2, B.Hold, xs, ys))
  +open = Equal.trans(Bool, S.has(id, S.holds(a)), S.has(id, List.append(&2, B.Hold, xs, B.Hold{id, x} <> ys)), True{}, Equal.cong(List<&2, B.Hold>, Bool, hs => S.has(id, hs), S.holds(a), List.append(&2, B.Hold, xs, B.Hold{id, x} <> ys), e), Keep.bkl.has_mid(id, x, xs, ys))
  held = Budget.budget_settle_keeps_hold_list(id, act, a, xs, x, ys, e, before, after)
  cost = {(Budget.budget_settle_charges(id, act, a, B.Cost{}, open), Budget.budget_settle_overrun_from_free(id, act, a, B.Cost{}, open)) : bsr.Part(B.Cost{}, id, out, expected)}
  tok = {(Budget.budget_settle_charges(id, act, a, B.Tok{}, open), Budget.budget_settle_overrun_from_free(id, act, a, B.Tok{}, open)) : bsr.Part(B.Tok{}, id, out, expected)}
  calls = {(Budget.budget_settle_charges(id, act, a, B.Calls{}, open), Budget.budget_settle_overrun_from_free(id, act, a, B.Calls{}, open)) : bsr.Part(B.Calls{}, id, out, expected)}
  reqs = {(Budget.budget_settle_charges(id, act, a, B.Reqs{}, open), Budget.budget_settle_overrun_from_free(id, act, a, B.Reqs{}, open)) : bsr.Part(B.Reqs{}, id, out, expected)}
  +exact = bsr.balances(id, out, expected, held, cost, tok, calls, reqs)
  +fa = Equal.trans(Bool, Budget.sp_fit_acct(out), Budget.sp_fit_acct(expected), True{}, Equal.cong(B.Acct, Bool, Budget.sp_fit_acct, out, expected, exact), room)
  fi = BE.be.and_l(LawsBase.wire_fits(id), Bool.and(Budget.sp_fit_amt(act), Budget.sp_fit_acct(a)), h)
  fits = bsr.retry_fit(id, again, out, fi, retry, fa)
  +answer = Budget.budget_entry_answers(FBg.QSettle{id, act, a}, h)
  -s = FBg.ffi(Budget.sp_w_req(FBg.QSettle{id, act, a}, ""))
  decoded = bsr.decode(out, s, fa, answer)
  same = Equal.trans(String, FBg.ffi(Budget.sp_w_req(FBg.QSettle{id, again, out}, "")), Budget.sp_w_acct(out, ""), s, bsr.retry(id, act, again, a, fits), Equal.sym(String, s, Budget.sp_w_acct(out, ""), answer))
  (out, (decoded, (exact, (Budget.budget_settle_conserves(id, act, a, d), same))))
