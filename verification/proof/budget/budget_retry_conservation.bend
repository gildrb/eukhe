import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/amt.bend as BA
import ./base/reserve.bend as BR
import ./base/settle.bend as BS
import ./base/tree.bend as BT
import ./budget_grant_within.bend as Within
import ./budget_refuse_held.bend as Held
import ./budget_refuse_stopped.bend as Stopped
import ./budget_settle_conserves.bend as Conserves

def regroup(+q: Nat, +z: Nat, +r: Nat) -> {Nat.add(q, Nat.add(z, r)) == Nat.add(Nat.add(z, q), r) : Nat}:
  %BS.bs.add_assoc_r(z, q, r) : {Nat.add(q, Nat.add(z, r)) == _ : Nat}
  BS.bs.add_lcomm(q, z, r)

def compose.sums(+z: Nat, +m: Nat, +i: Nat, +p: Nat, +q: Nat, +r: Nat, step: {Nat.add(z, q) == Nat.add(m, p) : Nat}, prior: {Nat.add(m, r) == Nat.add(i, q) : Nat}) -> {Nat.add(q, Nat.add(z, r)) == Nat.add(q, Nat.add(i, p)) : Nat}:
  %Equal.sym(Nat, Nat.add(q, Nat.add(i, p)), Nat.add(Nat.add(i, q), p), regroup(q, i, p)) : {Nat.add(q, Nat.add(z, r)) == _ : Nat}
  %prior : {Nat.add(q, Nat.add(z, r)) == Nat.add(_, p) : Nat}
  %BS.bs.add_rswap(m, p, r) : {Nat.add(q, Nat.add(z, r)) == _ : Nat}
  %step : {Nat.add(q, Nat.add(z, r)) == Nat.add(_, r) : Nat}
  regroup(q, z, r)

def compose(+z: Nat, +m: Nat, +i: Nat, +p: Nat, +q: Nat, +r: Nat, step: {Nat.add(z, q) == Nat.add(m, p) : Nat}, prior: {Nat.add(m, r) == Nat.add(i, q) : Nat}) -> {Nat.add(z, r) == Nat.add(i, p) : Nat}:
  BT.bt.add_cancel(q, Nat.add(z, r), Nat.add(i, p), compose.sums(z, m, i, p, q, r, step, prior))

def filter.one(b: Bool, -h: B.Hold, -xs: List<&2, B.Hold>, -ys: List<&2, B.Hold>, ih: {xs == ys : List<&2, B.Hold>}) -> {B.others.keep(b, h, xs) == Bool.pick(List<&2, B.Hold>, b, ys, h <> ys) : List<&2, B.Hold>}:
  match b:
    case True{}:
      ih
    case False{}:
      %ih : {h <> xs == h <> _ : List<&2, B.Hold>}
      {==}

def filter.exact(+id: Nat, +hs: List<&2, B.Hold>) -> {B.others(id, hs) == Budget.sp_without(hs, id) : List<&2, B.Hold>}:
  match hs:
    case Nil{}:
      {==}
    case Con{B.Hold{i, x}, t}:
      filter.one(Nat.is_eq(i, id), B.Hold{i, x}, B.others(id, t), Budget.sp_without(t, id), filter.exact(id, t))

def release.net(+d: B.Dim, +a: B.Acct, +id: Nat, +act: B.Amt, -out: B.Acct, eq: {out == B.settle(id, act, a) : B.Acct}) -> {Nat.add(S.net(d, out), S.at(d, S.over(a))) == Nat.add(S.net(d, a), S.at(d, S.over(out))) : Nat}:
  %Equal.sym(B.Acct, out, B.settle(id, act, a), eq) : {Nat.add(S.net(d, _), S.at(d, S.over(a))) == Nat.add(S.net(d, a), S.at(d, S.over(_))) : Nat}
  Budget.budget_settle_conserves(id, act, a, d)

def charged(+s: Nat, +i: Nat, +prior: Nat, +x: Nat, -out: Nat, prev: {s == Nat.add(i, prior) : Nat}, step: {out == Nat.add(s, x) : Nat}) -> {out == Nat.add(i, Nat.add(prior, x)) : Nat}:
  %BS.bs.add_assoc(i, prior, x) : {out == _ : Nat}
  %prev : {out == Nat.add(_, x) : Nat}
  step

def snapshot(+d: B.Dim, +a: B.Acct, sum: Nat) -> Budget.Audit:
  Budget.Book{S.at(d, S.free(a)), sum, S.at(d, S.over(a)), S.holds(a), True{}}

def aligned(+d: B.Dim, +a: B.Acct, -sum: Nat, -f: Nat, -o: Nat, -hs: List<&2, B.Hold>, -ok: Bool, valid: {ok == True{} : Bool}, held: {S.holds(a) == hs : List<&2, B.Hold>}, free: {S.at(d, S.free(a)) == f : Nat}, over: {S.at(d, S.over(a)) == o : Nat}) -> {snapshot(d, a, sum) == Budget.Book{f, sum, o, hs, ok} : Budget.Audit}:
  %valid : {Budget.Book{S.at(d, S.free(a)), sum, S.at(d, S.over(a)), S.holds(a), _} == Budget.Book{f, sum, o, hs, ok} : Budget.Audit}
  %held : {Budget.Book{S.at(d, S.free(a)), sum, S.at(d, S.over(a)), S.holds(a), ok} == Budget.Book{f, sum, o, _, ok} : Budget.Audit}
  %free : {Budget.Book{S.at(d, S.free(a)), sum, S.at(d, S.over(a)), S.holds(a), ok} == Budget.Book{_, sum, o, S.holds(a), ok} : Budget.Audit}
  %over : {Budget.Book{S.at(d, S.free(a)), sum, S.at(d, S.over(a)), S.holds(a), ok} == Budget.Book{S.at(d, S.free(a)), sum, _, S.holds(a), ok} : Budget.Audit}
  {==}

def booked(+d: B.Dim, +id: Nat, +act: B.Amt, +a: B.Acct, sum: Nat) -> Budget.Audit:
  Budget.Book{Budget.sp_settle_free(d, id, act, a), Nat.add(sum, S.at(d, act)), Budget.sp_settle_over(d, id, act, a), Budget.sp_without(S.holds(a), id), True{}}

def release.hit(+d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, +act: B.Amt, +sum: Nat, +found: {S.has(id, S.holds(a)) == True{} : Bool}, ih: Budget.sp_accounted(snapshot(d, a, sum), d, initial, a)) -> Budget.sp_accounted(booked(d, id, act, a, sum), d, initial, B.settle(id, act, a)):
  match a:
    case B.Acct{f, s, l, o, hs, u}:
      (valid, (held, (spent, (free, (over, (lent, (until, net))))))) = ih
      %BS.bs.open(id, act, f, s, l, o, hs, u, found) : Budget.sp_accounted(booked(d, id, act, a, sum), d, initial, _)
      +take = B.settle.take(B.add4(f, B.owed(id, hs)), act, s, l, o, B.others(id, hs), u)
      cons = release.net(d, a, id, act, take, BS.bs.open(id, act, f, s, l, o, hs, u, found))
      new_n = compose(S.net(d, take), S.net(d, a), S.net(d, initial), S.at(d, S.over(take)), S.at(d, S.over(a)), S.at(d, S.over(initial)), cons, net)
      new_s = charged(S.at(d, s), S.at(d, S.spent(initial)), sum, S.at(d, act), S.at(d, B.add4(s, act)), spent, BA.ba.at_add4(s, act, d))
      new_f = Equal.sym(Nat, Budget.sp_settle_free(d, id, act, a), S.at(d, B.sub4(B.add4(f, B.owed(id, hs)), act)), BS.bs.at_free(d, id, f, hs, act))
      new_o = Equal.sym(Nat, Budget.sp_settle_over(d, id, act, a), S.at(d, B.add4(o, B.sub4(act, B.add4(f, B.owed(id, hs))))), BS.bs.at_over(d, id, o, act, f, hs))
      ({==}, (filter.exact(id, hs), (new_s, (new_f, (new_o, (lent, (until, new_n)))))))
def release.case(open: Bool, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, +act: B.Amt, +sum: Nat, seen: {open == S.has(id, S.holds(a)) : Bool}, ih: Budget.sp_accounted(snapshot(d, a, sum), d, initial, a)) -> Budget.sp_accounted(Budget.sp_bill(d, id, S.at(d, act), snapshot(d, a, sum)), d, initial, B.settle(id, act, a)):
  match open:
    case False{}:
      +miss = seen
      %Equal.sym(B.Acct, B.settle(id, act, a), a, BS.bs.inert(id, act, a, Equal.sym(Bool, False{}, S.has(id, S.holds(a)), miss))) : Budget.sp_accounted(Budget.sp_bill(d, id, S.at(d, act), snapshot(d, a, sum)), d, initial, _)
      %miss : Budget.sp_accounted(Bool.pick(Budget.Audit, _, booked(d, id, act, a, sum), snapshot(d, a, sum)), d, initial, a)
      ih
    case True{}:
      +hit = seen
      %hit : Budget.sp_accounted(Bool.pick(Budget.Audit, _, booked(d, id, act, a, sum), snapshot(d, a, sum)), d, initial, B.settle(id, act, a))
      release.hit(d, initial, a, id, act, sum, Equal.sym(Bool, True{}, S.has(id, S.holds(a)), hit), ih)

def release(+book: Budget.Audit, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, +act: B.Amt, ih: Budget.sp_accounted(book, d, initial, a)) -> Budget.sp_accounted(Budget.sp_bill(d, id, S.at(d, act), book), d, initial, B.settle(id, act, a)):
  match book:
    case Budget.Book{f, sum, o, hs, ok}:
      (valid, (held, (spent, (free, (over, (lent, (until, net))))))) = ih
      %aligned(d, a, sum, f, o, hs, ok, valid, held, free, over) : Budget.sp_accounted(Budget.sp_bill(d, id, S.at(d, act), _), d, initial, B.settle(id, act, a))
      release.case(S.has(id, S.holds(a)), d, initial, a, id, act, sum, {==}, ({==}, ({==}, (spent, ({==}, ({==}, (lent, (until, net))))))))

def recover(+book: Budget.Audit, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, ih: Budget.sp_accounted(book, d, initial, a)) -> Budget.sp_accounted(Budget.sp_record(Budget.Recovered{id}, d, book), d, initial, B.settle(id, B.owed(id, S.holds(a)), a)):
  match book:
    case Budget.Book{f, sum, o, hs, ok}:
      (valid, (held, (spent, (free, (over, (lent, (until, net))))))) = ih
      %aligned(d, a, sum, f, o, hs, ok, valid, held, free, over) : Budget.sp_accounted(Budget.sp_record(Budget.Recovered{id}, d, _), d, initial, B.settle(id, B.owed(id, S.holds(a)), a))
      %BS.bs.owed_at(id, d, S.holds(a)) : Budget.sp_accounted(Budget.sp_bill(d, id, _, snapshot(d, a, sum)), d, initial, B.settle(id, B.owed(id, S.holds(a)), a))
      release.case(S.has(id, S.holds(a)), d, initial, a, id, B.owed(id, S.holds(a)), sum, {==}, ({==}, ({==}, (spent, ({==}, ({==}, (lent, (until, net))))))))

def reserve.out(+a: B.Acct, id: Nat, +x: B.Amt) -> B.Acct:
  B.Acct{B.sub4(S.free(a), x), S.spent(a), S.lent(a), S.over(a), B.Hold{id, x} <> S.holds(a), S.until(a)}

def reserve.net(+d: B.Dim, +a: B.Acct, +id: Nat, +x: B.Amt, pay: {Nat.add(S.at(d, S.free(reserve.out(a, id, x))), S.at(d, x)) == S.at(d, S.free(a)) : Nat}) -> {S.net(d, a) == S.net(d, reserve.out(a, id, x)) : Nat}:
  match a:
    case B.Acct{f, s, l, o, hs, u}:
      %pay : {Nat.add(_, Nat.add(S.held(d, hs), Nat.add(S.at(d, s), S.at(d, l)))) == S.net(d, reserve.out(a, id, x)) : Nat}
      BS.bs.in(S.at(d, B.sub4(f, x)), S.at(d, x), S.held(d, hs), Nat.add(S.at(d, s), S.at(d, l)))

def reserve.issue(+book: Budget.Audit, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, +x: B.Amt, fresh: {S.has(id, S.holds(a)) == False{} : Bool}, pay: {Nat.add(S.at(d, S.free(reserve.out(a, id, x))), S.at(d, x)) == S.at(d, S.free(a)) : Nat}, ih: Budget.sp_accounted(book, d, initial, a)) -> Budget.sp_accounted(Budget.sp_record(Budget.Issued{id, x}, d, book), d, initial, reserve.out(a, id, x)):
  match book:
    case Budget.Book{f, sum, o, hs, ok}:
      (valid, (held, (spent, (free, (over, (lent, (until, net))))))) = ih
      %aligned(d, a, sum, f, o, hs, ok, valid, held, free, over) : Budget.sp_accounted(Budget.sp_record(Budget.Issued{id, x}, d, _), d, initial, reserve.out(a, id, x))
      %Equal.sym(Bool, S.has(id, S.holds(a)), False{}, fresh) : Budget.sp_accounted(Budget.Book{Nat.sub(S.at(d, S.free(a)), S.at(d, x)), sum, S.at(d, S.over(a)), B.Hold{id, x} <> S.holds(a), Bool.and(Bool.not(_), True{})}, d, initial, reserve.out(a, id, x))
      new_n = Equal.trans(Nat, Nat.add(S.net(d, reserve.out(a, id, x)), S.at(d, S.over(initial))), Nat.add(S.net(d, a), S.at(d, S.over(initial))), Nat.add(S.net(d, initial), S.at(d, S.over(a))), Equal.cong(Nat, Nat, n => Nat.add(n, S.at(d, S.over(initial))), S.net(d, reserve.out(a, id, x)), S.net(d, a), Equal.sym(Nat, S.net(d, a), S.net(d, reserve.out(a, id, x)), reserve.net(d, a, id, x, pay))), net)
      ({==}, ({==}, (spent, (BA.ba.at_sub4(S.free(a), x, d), ({==}, (lent, (until, new_n)))))))

def refused(-g: B.Grant, -w: B.Why, -p: B.Phase, -b: Bool, no: {g == B.Refused{w, p} : B.Grant}, yes: {S.granted(g) == True{} : Bool}) -> {b == False{} : Bool}:
  bad = Equal.trans(Bool, False{}, S.granted(g), True{}, Equal.cong(B.Grant, Bool, z => S.granted(z), B.Refused{w, p}, g, Equal.sym(B.Grant, g, B.Refused{w, p}, no)), yes)
  BS.bs.absurd_ft({b == False{} : Bool}, bad)

def reserve.fresh(allowed: Bool, held: Bool, +use: B.Use, +p: B.Phase, +id: Nat, +now: Nat, +base: B.Ask, +keep: B.Ask, +step: B.Ask, +want: B.Ask, +less: List<&2, B.Ask>, +a: B.Acct, ok: {S.allows(p, use) == allowed : Bool}, has: {S.has(id, S.holds(a)) == held : Bool}, granted: {S.granted(B.reserve(use, p, id, now, base, keep, step, want, less, a)) == True{} : Bool}) -> {S.has(id, S.holds(a)) == False{} : Bool}:
  match allowed held:
    case False{} _:
      refused(B.reserve(use, p, id, now, base, keep, step, want, less, a), B.Stopped{}, p, S.has(id, S.holds(a)), Budget.budget_refuse_stopped(use, p, id, now, base, keep, step, want, less, a, ok), granted)
    case True{} True{}:
      refused(B.reserve(use, p, id, now, base, keep, step, want, less, a), B.Held{}, p, S.has(id, S.holds(a)), Budget.budget_refuse_held(use, p, id, now, base, keep, step, want, less, a, ok, has), granted)
    case True{} False{}:
      has

def reserve.ok(+book: Budget.Audit, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +id: Nat, +x: B.Amt, +out: B.Acct, +exact: {reserve.out(a, id, x) == out : B.Acct}, fresh: {S.has(id, S.holds(a)) == False{} : Bool}, pay: {Nat.add(S.at(d, S.free(out)), S.at(d, x)) == S.at(d, S.free(a)) : Nat}, ih: Budget.sp_accounted(book, d, initial, a)) -> Budget.sp_accounted(Budget.sp_record(Budget.Issued{id, x}, d, book), d, initial, out):
  %exact : Budget.sp_accounted(Budget.sp_record(Budget.Issued{id, x}, d, book), d, initial, _)
  cost = Equal.cong(B.Acct, Nat, acct => Nat.add(S.at(d, S.free(acct)), S.at(d, x)), reserve.out(a, id, x), out, exact)
  reserve.issue(book, d, initial, a, id, x, fresh, Equal.trans(Nat, Nat.add(S.at(d, B.sub4(S.free(a), x)), S.at(d, x)), Nat.add(S.at(d, S.free(out)), S.at(d, x)), S.at(d, S.free(a)), cost, pay), ih)

def reserve.grant(+use: B.Use, +p: B.Phase, +id: Nat, +now: Nat, +base: B.Ask, +keep: B.Ask, +step: B.Ask, +want: B.Ask, +less: List<&2, B.Ask>, +a: B.Acct, +i: Nat, +c: B.Ask, +out: B.Acct, +low: Bool, +d: B.Dim, exact: BR.br.ResA(B.Granted{i, c, out, low}, use, p, id, now, base, keep, step, want, less, a), pay: {Nat.add(S.at(d, S.free(out)), S.at(d, S.amt(c))) == S.at(d, S.free(a)) : Nat} & {S.fits_in(use, base, keep, c, S.free(a), d) == True{} : Bool}, +initial: B.Acct, +book: Budget.Audit, fresh: {S.has(id, S.holds(a)) == False{} : Bool}, ih: Budget.sp_accounted(book, d, initial, a)) -> Budget.sp_accounted(Budget.sp_record(Budget.Issued{id, S.amt(c)}, d, book), d, initial, out):
  (nth, (none, (fit, (shape, notice)))) = exact
  (moved, fits) = pay
  reserve.ok(book, d, initial, a, id, S.amt(c), out, shape, fresh, moved, ih)

def decision(+g: B.Grant, +d: B.Dim, +initial: B.Acct, +a: B.Acct, +rs: List<&2, Budget.Receipt>, +use: B.Use, +p: B.Phase, +id: Nat, +now: Nat, +base: B.Ask, +keep: B.Ask, +step: B.Ask, +want: B.Ask, +less: List<&2, B.Ask>, +eq: {B.reserve(use, p, id, now, base, keep, step, want, less, a) == g : B.Grant}, ih: Budget.sp_conserved(Budget.Ran{a, rs}, d, initial)) -> Budget.sp_conserved(Budget.sp_decision(g, id, a, rs), d, initial):
  match g:
    case B.Refused{w, phase}:
      ih
    case B.Granted{i, c, out, low}:
      yes = Equal.cong(B.Grant, Bool, z => S.granted(z), B.reserve(use, p, id, now, base, keep, step, want, less, a), g, eq)
      fresh = reserve.fresh(S.allows(p, use), S.has(id, S.holds(a)), use, p, id, now, base, keep, step, want, less, a, {==}, {==}, yes)
      exact = BR.br.res_is(use, p, id, now, base, keep, step, want, less, a, g, eq)
      pay = Budget.budget_grant_within(use, p, id, now, base, keep, step, want, less, a, i, c, out, low, d, eq)
      reserve.grant(use, p, id, now, base, keep, step, want, less, a, i, c, out, low, d, exact, pay, initial, Budget.sp_audit(rs, d, initial), fresh, ih)

def attempt(+run: Budget.BudgetRun, +d: B.Dim, +initial: B.Acct, +use: B.Use, +p: B.Phase, +id: Nat, +now: Nat, +base: B.Ask, +keep: B.Ask, +step: B.Ask, +want: B.Ask, +less: List<&2, B.Ask>, ih: Budget.sp_conserved(run, d, initial)) -> Budget.sp_conserved(Budget.sp_attempt(run, use, p, id, now, base, keep, step, want, less), d, initial):
  match run:
    case Budget.Ran{a, rs}:
      decision(B.reserve(use, p, id, now, base, keep, step, want, less, a), d, initial, a, rs, use, p, id, now, base, keep, step, want, less, {==}, ih)

def report(+run: Budget.BudgetRun, +d: B.Dim, +initial: B.Acct, +id: Nat, +act: B.Amt, ih: Budget.sp_conserved(run, d, initial)) -> Budget.sp_conserved(Budget.sp_report(run, id, act), d, initial):
  match run:
    case Budget.Ran{a, rs}:
      release(Budget.sp_audit(rs, d, initial), d, initial, a, id, act, ih)

def full(+run: Budget.BudgetRun, +d: B.Dim, +initial: B.Acct, +id: Nat, ih: Budget.sp_conserved(run, d, initial)) -> Budget.sp_conserved(Budget.sp_recover(run, id), d, initial):
  match run:
    case Budget.Ran{a, rs}:
      recover(Budget.sp_audit(rs, d, initial), d, initial, a, id, ih)

def history(+h: Budget.BudgetHistory, +d: B.Dim, +a: B.Acct) -> Budget.sp_conserved(Budget.sp_run(h, a), d, a):
  match h:
    case Budget.Begin{}:
      ({==}, ({==}, (Equal.sym(Nat, Nat.add(S.at(d, S.spent(a)), 0n), S.at(d, S.spent(a)), BS.bs.add_zero(S.at(d, S.spent(a)))), ({==}, ({==}, ({==}, ({==}, {==})))))))
    case Budget.Reserve{prior, use, p, id, now, base, keep, step, want, less}:
      attempt(Budget.sp_run(prior, a), d, a, use, p, id, now, base, keep, step, want, less, history(prior, d, a))
    case Budget.Settle{prior, id, actual}:
      report(Budget.sp_run(prior, a), d, a, id, actual, history(prior, d, a))
    case Budget.Recover{prior, id}:
      full(Budget.sp_run(prior, a), d, a, id, history(prior, d, a))

def or.left(+a: Bool, -b: Bool, no: {Bool.or(a, b) == False{} : Bool}) -> {a == False{} : Bool}:
  match a:
    case True{}:
      no
    case False{}:
      {==}

def or.right(+a: Bool, -b: Bool, no: {Bool.or(a, b) == False{} : Bool}) -> {b == False{} : Bool}:
  match a:
    case True{}:
      BS.bs.absurd_tf({b == False{} : Bool}, no)
    case False{}:
      no

def or.miss(-a: Bool, -b: Bool, x: {a == False{} : Bool}, y: {b == False{} : Bool}) -> {Bool.or(a, b) == False{} : Bool}:
  %Equal.sym(Bool, a, False{}, x) : {Bool.or(_, b) == False{} : Bool}
  y

def filter.miss.one(same: Bool, -i: Nat, -x: B.Amt, -j: Nat, -t: List<&2, B.Hold>, other: {Nat.is_eq(i, j) == False{} : Bool}, ih: {S.has(j, t) == False{} : Bool}) -> {S.has(j, Bool.pick(List<&2, B.Hold>, same, t, B.Hold{i, x} <> t)) == False{} : Bool}:
  match same:
    case True{}:
      ih
    case False{}:
      or.miss(Nat.is_eq(i, j), S.has(j, t), other, ih)

def filter.miss(+hs: List<&2, B.Hold>, +id: Nat, +j: Nat, +absent: {S.has(j, hs) == False{} : Bool}) -> {S.has(j, Budget.sp_without(hs, id)) == False{} : Bool}:
  match hs:
    case Nil{}:
      {==}
    case Con{B.Hold{i, x}, t}:
      other = or.left(Nat.is_eq(i, j), S.has(j, t), absent)
      rest = or.right(Nat.is_eq(i, j), S.has(j, t), absent)
      filter.miss.one(Nat.is_eq(i, id), i, x, j, Budget.sp_without(t, id), other, filter.miss(t, id, j, rest))

def present(book: Budget.Audit, id: Nat) -> Bool:
  match book:
    case Budget.Book{f, s, o, hs, ok}:
      S.has(id, hs)

def absent.pick(b: Bool, -a: Budget.Audit, -c: Budget.Audit, -j: Nat, l: {present(a, j) == False{} : Bool}, r: {present(c, j) == False{} : Bool}) -> {present(Bool.pick(Budget.Audit, b, a, c), j) == False{} : Bool}:
  match b:
    case True{}:
      l
    case False{}:
      r

def absent.bill(+book: Budget.Audit, +d: B.Dim, +id: Nat, +n: Nat, +j: Nat, +miss: {present(book, j) == False{} : Bool}) -> {present(Budget.sp_bill(d, id, n, book), j) == False{} : Bool}:
  match book:
    case Budget.Book{f, s, o, hs, ok}:
      +avail = Nat.add(f, S.held_of(id, d, hs))
      absent.pick(S.has(id, hs), Budget.Book{Nat.sub(avail, n), Nat.add(s, n), Nat.add(o, Nat.sub(n, avail)), Budget.sp_without(hs, id), ok}, book, j, filter.miss(hs, id, j, miss), miss)

def absent.recover(+book: Budget.Audit, +d: B.Dim, +id: Nat, +j: Nat, miss: {present(book, j) == False{} : Bool}) -> {present(Budget.sp_record(Budget.Recovered{id}, d, book), j) == False{} : Bool}:
  match book:
    case Budget.Book{f, s, o, hs, ok}:
      absent.bill(book, d, id, S.held_of(id, d, hs), j, miss)

def absent.issue(+book: Budget.Audit, -d: B.Dim, +id: Nat, -x: B.Amt, +j: Nat, other: {Nat.is_eq(id, j) == False{} : Bool}, miss: {present(book, j) == False{} : Bool}) -> {present(Budget.sp_record(Budget.Issued{id, x}, d, book), j) == False{} : Bool}:
  match book:
    case Budget.Book{f, s, o, hs, ok}:
      or.miss(Nat.is_eq(id, j), S.has(j, hs), other, miss)

def absent(+rs: List<&2, Budget.Receipt>, +d: B.Dim, +a: B.Acct, +j: Nat, start: {S.has(j, S.holds(a)) == False{} : Bool}, +none: {Budget.sp_regranted(rs, j) == False{} : Bool}) -> {present(Budget.sp_audit(rs, d, a), j) == False{} : Bool}:
  match rs:
    case Nil{}:
      start
    case Con{Budget.Issued{id, x}, t}:
      other = or.left(Nat.is_eq(id, j), Budget.sp_regranted(t, j), none)
      rest = or.right(Nat.is_eq(id, j), Budget.sp_regranted(t, j), none)
      absent.issue(Budget.sp_audit(t, d, a), d, id, x, j, other, absent(t, d, a, j, start, rest))
    case Con{Budget.Reported{id, x}, t}:
      absent.bill(Budget.sp_audit(t, d, a), d, id, S.at(d, x), j, absent(t, d, a, j, start, none))
    case Con{Budget.Recovered{id}, t}:
      absent.recover(Budget.sp_audit(t, d, a), d, id, j, absent(t, d, a, j, start, none))

def retry.closed(book: Budget.Audit, -d: B.Dim, -initial: B.Acct, -out: B.Acct, -j: Nat, inv: Budget.sp_accounted(book, d, initial, out), miss: {present(book, j) == False{} : Bool}) -> {S.has(j, S.holds(out)) == False{} : Bool}:
  match book:
    case Budget.Book{f, s, o, hs, ok}:
      (valid, (held, rest)) = inv
      %Equal.sym(List<&2, B.Hold>, S.holds(out), hs, held) : {S.has(j, _) == False{} : Bool}
      miss

def retry(run: Budget.BudgetRun, +d: B.Dim, +initial: B.Acct, +j: Nat, +again: B.Amt, start: {S.has(j, S.holds(initial)) == False{} : Bool}, inv: Budget.sp_conserved(run, d, initial)) -> Budget.sp_retry_inert(run, j, again):
  match run:
    case Budget.Ran{+out, +rs}:
      none => BS.bs.inert(j, again, out, retry.closed(Budget.sp_audit(rs, d, initial), d, initial, out, j, inv, absent(rs, d, initial, j, start, none)))

def Budget.budget_retry_conservation(h, a, d, id, actual, again):
  +post = B.settle(id, actual, a)
  (history(h, d, a), retry(Budget.sp_run(h, post), d, post, id, again, BS.bs.settled(id, actual, a), history(h, d, post)))
