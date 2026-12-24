import Base
import ../bend/cron.bend as Cr
import ../bend/cron_store.bend as CS
import ../bend/cron_beats.bend as CB
import ../bend/ffi_cron.bend as FC
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./cron_store.bend as CronStore

law cron_fires_once:
  for +evs: List<&2, Cr.Ev>
  Cr.FiresAll(Cr.S.recs(Cr.run(evs)))

law cron_once_finished_after_end:
  for +evs: List<&2, Cr.Ev>
  Cr.EndsAll(Cr.S.recs(Cr.run(evs)))

law cron_never_drops:
  for +s: Cr.S
  for +e: Cr.Ev
  for +t: Nat
  for +i: Nat
  {Cr.Ev.is_corrupt(e) == False{} : Bool} -> Cr.Keeps(t, i, s, Cr.step(s, e))

law cron_claim_owned:
  for +s: Cr.S
  for +e: Cr.Ev
  for +i: Nat
  for +x: Nat
  for +o: Nat
  {Cr.Ev.is_corrupt(e) == False{} : Bool} -> {Cr.claim_of(i, Cr.S.recs(s)) == Some{Cr.Claim{x, o}} : Maybe<&2, Cr.Claim>} -> Or({Cr.claim_of(i, Cr.S.recs(Cr.step(s, e))) == Some{Cr.Claim{x, o}} : Maybe<&2, Cr.Claim>}, Or({Cr.Ev.by(e) == Some{o} : Maybe<&2, Nat>}, {Cr.has(o, Cr.S.dead(s)) == True{} : Bool}))

law cron_backoff_bounded:
  for +evs: List<&2, Cr.Ev>
  for +s: Cr.S
  for +e: Cr.Ev
  for +i: Nat
  for +k: Nat
  for +c: Nat
  for +nx: Maybe<&2, Nat>
  (Cr.StopsAll(Cr.S.recs(Cr.run(evs))) & (({Cr.Ev.is_user(e) == False{} : Bool} -> Cr.StaysPaused(i, s, Cr.step(s, e))) & ({Nat.is_le(Cr.delay(k), Cr.delay(1n+k)) == True{} : Bool} & {Nat.is_le(Nat.add(c, Cr.delay(k)), Cr.later(nx, Nat.add(c, Cr.delay(k)))) == True{} : Bool})))

def minute_spec() -> Nat:
  60000n

def spell_status(st: Cr.Status, rest: String) -> String:
  match st:
    case Cr.Active{}:
      Wr.put_nat(0n, rest)
    case Cr.Paused{}:
      Wr.put_nat(1n, rest)
    case Cr.Finished{}:
      Wr.put_nat(2n, rest)
    case Cr.Cancelled{}:
      Wr.put_nat(3n, rest)

def spell_plan(p: CS.Plan, rest: String) -> String:
  match p:
    case CS.POnce{}:
      Wr.put_nat(0n, rest)
    case CS.PEvery{ms}:
      Wr.put_nat(1n, Wr.put_nat(ms, rest))
    case CS.PRule{}:
      Wr.put_nat(2n, rest)

def spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def spell_fact(f: CS.Fact, rest: String) -> String:
  match f:
    case CS.Fact{st, p, nx, k}:
      spell_status(st, spell_plan(p, spell_mnat(nx, Wr.put_nat(k, rest))))

def spell_who(w: CS.Who, rest: String) -> String:
  match w:
    case CS.Mine{b}:
      Wr.put_nat(0n, Wr.put_bool(b, rest))
    case CS.Theirs{b}:
      Wr.put_nat(1n, Wr.put_bool(b, rest))

def spell_how(h: CS.Halt, rest: String) -> String:
  match h:
    case CS.HPause{}:
      Wr.put_nat(0n, rest)
    case CS.HStop{}:
      Wr.put_nat(1n, rest)
    case CS.HDelete{}:
      Wr.put_nat(2n, rest)

def spell_ask(a: CS.Ask) -> String:
  match a:
    case CS.AskTake{f, c, d, n}:
      Wr.put_nat(0n, spell_fact(f, Wr.put_bool(c, Wr.put_nat(d, Wr.put_nat(n, "")))))
    case CS.AskClear{w}:
      Wr.put_nat(1n, spell_who(w, ""))
    case CS.AskRecover{f, c}:
      Wr.put_nat(2n, spell_fact(f, Wr.put_bool(c, "")))
    case CS.AskFinish{f, r, b, n}:
      Wr.put_nat(3n, spell_fact(f, Wr.put_bool(r, Wr.put_bool(b, Wr.put_nat(n, "")))))
    case CS.AskCancel{f}:
      Wr.put_nat(4n, spell_fact(f, ""))
    case CS.AskResume{f, n}:
      Wr.put_nat(5n, spell_fact(f, Wr.put_nat(n, "")))
    case CS.AskHalt{f, h}:
      Wr.put_nat(6n, spell_fact(f, spell_how(h, "")))
    case CS.AskEdit{f, m}:
      Wr.put_nat(7n, spell_fact(f, spell_mnat(m, "")))
    case CS.AskMake{n}:
      Wr.put_nat(8n, Wr.put_nat(n, ""))
    case CS.AskOpen{b}:
      Wr.put_nat(9n, Wr.put_bool(b, ""))

def plan_fits(p: CS.Plan) -> Bool:
  match p:
    case CS.POnce{}:
      True{}
    case CS.PEvery{ms}:
      LawsBase.wire_fits(ms)
    case CS.PRule{}:
      True{}

def fact_fits(f: CS.Fact) -> Bool:
  match f:
    case CS.Fact{st, p, nx, k}:
      Bool.and(plan_fits(p), Bool.and(LawsBase.core_mfits(nx), LawsBase.wire_fits(k)))

def ask_fits(a: CS.Ask) -> Bool:
  match a:
    case CS.AskTake{f, c, d, n}:
      Bool.and(fact_fits(f), Bool.and(LawsBase.wire_fits(d), LawsBase.wire_fits(n)))
    case CS.AskClear{w}:
      True{}
    case CS.AskRecover{f, c}:
      fact_fits(f)
    case CS.AskFinish{f, r, b, n}:
      Bool.and(fact_fits(f), LawsBase.wire_fits(n))
    case CS.AskCancel{f}:
      fact_fits(f)
    case CS.AskResume{f, n}:
      Bool.and(fact_fits(f), LawsBase.wire_fits(n))
    case CS.AskHalt{f, h}:
      fact_fits(f)
    case CS.AskEdit{f, m}:
      Bool.and(fact_fits(f), LawsBase.core_mfits(m))
    case CS.AskMake{n}:
      LawsBase.wire_fits(n)
    case CS.AskOpen{b}:
      True{}

def spell_next(n: CS.Next, rest: String) -> String:
  match n:
    case CS.NNone{}:
      Wr.put_nat(0n, rest)
    case CS.NAt{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))
    case CS.NRoll{}:
      Wr.put_nat(2n, rest)

def spell_took(t: CS.Took, rest: String) -> String:
  match t:
    case CS.Keep{}:
      Wr.put_nat(0n, rest)
    case CS.Roll{n}:
      Wr.put_nat(1n, spell_next(n, rest))
    case CS.Claimed{n}:
      Wr.put_nat(2n, spell_next(n, rest))

def spell_back(b: CS.Back, rest: String) -> String:
  match b:
    case CS.Kept{}:
      Wr.put_nat(0n, rest)
    case CS.Interrupted{st, m}:
      Wr.put_nat(1n, spell_status(st, spell_mnat(m, rest)))
    case CS.Refire{}:
      Wr.put_nat(2n, rest)

def spell_fin(x: CS.Fin, rest: String) -> String:
  match x:
    case CS.Untouched{}:
      Wr.put_nat(0n, rest)
    case CS.Ran{st, n, k}:
      Wr.put_nat(1n, spell_status(st, spell_next(n, Wr.put_nat(k, rest))))
    case CS.Skipped{st, n, k}:
      Wr.put_nat(2n, spell_status(st, spell_next(n, Wr.put_nat(k, rest))))

def spell_cut(x: CS.Cut, rest: String) -> String:
  match x:
    case CS.Same{}:
      Wr.put_nat(0n, rest)
    case CS.Cut{st, m}:
      Wr.put_nat(1n, spell_status(st, spell_mnat(m, rest)))

def spell_again(x: CS.Again, rest: String) -> String:
  match x:
    case CS.Resumed{st, n, k}:
      Wr.put_nat(0n, spell_status(st, spell_next(n, Wr.put_nat(k, rest))))
    case CS.Ended{}:
      Wr.put_nat(1n, rest)
    case CS.NotRecurring{}:
      Wr.put_nat(2n, rest)

def spell_edit(x: CS.Edit, rest: String) -> String:
  match x:
    case CS.Locked{}:
      Wr.put_nat(0n, rest)
    case CS.Edited{st, m}:
      Wr.put_nat(1n, spell_status(st, spell_mnat(m, rest)))

def spell_made(x: CS.Made, rest: String) -> String:
  match x:
    case CS.Made{st, n, k}:
      spell_status(st, Wr.put_nat(n, Wr.put_nat(k, rest)))

def spell_answer(a: CS.Ask) -> String:
  match a:
    case CS.AskTake{f, c, d, n}:
      spell_took(CronStore.take_spec(f, c, d, n), "")
    case CS.AskClear{w}:
      Wr.put_bool(CronStore.clear_spec(w), "")
    case CS.AskRecover{f, c}:
      spell_back(CronStore.recover_spec(f, c), "")
    case CS.AskFinish{f, r, b, n}:
      spell_fin(CronStore.finish_spec(minute_spec(), f, r, b, n), "")
    case CS.AskCancel{f}:
      spell_cut(CronStore.cancel_spec(f), "")
    case CS.AskResume{f, n}:
      spell_again(CronStore.resume_spec(f, n), "")
    case CS.AskHalt{f, h}:
      spell_cut(CronStore.halt_spec(f, h), "")
    case CS.AskEdit{f, m}:
      spell_edit(CronStore.edit_spec(f, m), "")
    case CS.AskMake{n}:
      spell_made(CronStore.make_spec(n), "")
    case CS.AskOpen{b}:
      Wr.put_bool(CronStore.open_spec(b), "")

def read_status.tag(t: Nat, s: String) -> Wr.Dec<Cr.Status>:
  match t:
    case 0n:
      Wr.Got{Cr.Active{}, s}
    case 1n:
      Wr.Got{Cr.Paused{}, s}
    case 2n:
      Wr.Got{Cr.Finished{}, s}
    case 3n:
      Wr.Got{Cr.Cancelled{}, s}
    case 4n+p:
      Wr.Bad{}

def read_status(r: Wr.Dec<Nat>) -> Wr.Dec<Cr.Status>:
  match r:
    case Wr.Got{t, s}:
      read_status.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_plan.every(r: Wr.Dec<Nat>) -> Wr.Dec<CS.Plan>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{CS.PEvery{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_plan.tag(t: Nat, s: String) -> Wr.Dec<CS.Plan>:
  match t:
    case 0n:
      Wr.Got{CS.POnce{}, s}
    case 1n:
      read_plan.every(Wr.get_nat(s))
    case 2n:
      Wr.Got{CS.PRule{}, s}
    case 3n+p:
      Wr.Bad{}

def read_plan(r: Wr.Dec<Nat>) -> Wr.Dec<CS.Plan>:
  match r:
    case Wr.Got{t, s}:
      read_plan.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_mnat.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Some{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_mnat.tag(t: Nat, s: String) -> Wr.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      Wr.Got{None{}, s}
    case 1n:
      read_mnat.some(Wr.get_nat(s))
    case 2n+p:
      Wr.Bad{}

def read_mnat(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      read_mnat.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_fact.streak(st: Cr.Status, p: CS.Plan, m: Maybe<&2, Nat>, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Fact>:
  match r:
    case Wr.Got{k, s}:
      Wr.Got{CS.Fact{st, p, m, k}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_fact.next(st: Cr.Status, p: CS.Plan, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<CS.Fact>:
  match r:
    case Wr.Got{m, s}:
      read_fact.streak(st, p, m, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_fact.plan(st: Cr.Status, r: Wr.Dec<CS.Plan>) -> Wr.Dec<CS.Fact>:
  match r:
    case Wr.Got{p, s}:
      read_fact.next(st, p, read_mnat(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_fact.status(r: Wr.Dec<Cr.Status>) -> Wr.Dec<CS.Fact>:
  match r:
    case Wr.Got{st, s}:
      read_fact.plan(st, read_plan(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_fact(s: String) -> Wr.Dec<CS.Fact>:
  read_fact.status(read_status(Wr.get_nat(s)))

def read_take.now(f: CS.Fact, c: Bool, d: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{CS.AskTake{f, c, d, n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_take.due(f: CS.Fact, c: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{d, s}:
      read_take.now(f, c, d, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_take.claimed(f: CS.Fact, r: Wr.Dec<Bool>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{c, s}:
      read_take.due(f, c, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_take(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_take.claimed(f, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_who.mine(r: Wr.Dec<Bool>) -> Wr.Dec<CS.Who>:
  match r:
    case Wr.Got{b, s}:
      Wr.Got{CS.Mine{b}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_who.theirs(r: Wr.Dec<Bool>) -> Wr.Dec<CS.Who>:
  match r:
    case Wr.Got{b, s}:
      Wr.Got{CS.Theirs{b}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_who.tag(t: Nat, s: String) -> Wr.Dec<CS.Who>:
  match t:
    case 0n:
      read_who.mine(Wr.get_bool(s))
    case 1n:
      read_who.theirs(Wr.get_bool(s))
    case 2n+p:
      Wr.Bad{}

def read_who(r: Wr.Dec<Nat>) -> Wr.Dec<CS.Who>:
  match r:
    case Wr.Got{t, s}:
      read_who.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_clear(r: Wr.Dec<CS.Who>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{w, s}:
      Wr.Got{CS.AskClear{w}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_recover.cleared(f: CS.Fact, r: Wr.Dec<Bool>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{c, s}:
      Wr.Got{CS.AskRecover{f, c}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_recover(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_recover.cleared(f, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_finish.now(f: CS.Fact, a: Bool, b: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{CS.AskFinish{f, a, b, n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_finish.failed(f: CS.Fact, a: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{b, s}:
      read_finish.now(f, a, b, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_finish.ran(f: CS.Fact, r: Wr.Dec<Bool>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{a, s}:
      read_finish.failed(f, a, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_finish(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_finish.ran(f, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_cancel(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      Wr.Got{CS.AskCancel{f}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_resume.now(f: CS.Fact, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{CS.AskResume{f, n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_resume(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_resume.now(f, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_halt.how(f: CS.Fact, t: Nat, s: String) -> Wr.Dec<CS.Ask>:
  match t:
    case 0n:
      Wr.Got{CS.AskHalt{f, CS.HPause{}}, s}
    case 1n:
      Wr.Got{CS.AskHalt{f, CS.HStop{}}, s}
    case 2n:
      Wr.Got{CS.AskHalt{f, CS.HDelete{}}, s}
    case 3n+p:
      Wr.Bad{}

def read_halt.tag(f: CS.Fact, r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{t, s}:
      read_halt.how(f, t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_halt(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_halt.tag(f, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_edit.at(f: CS.Fact, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{m, s}:
      Wr.Got{CS.AskEdit{f, m}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_edit(r: Wr.Dec<CS.Fact>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{f, s}:
      read_edit.at(f, read_mnat(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_make(r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{CS.AskMake{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_open(r: Wr.Dec<Bool>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{b, s}:
      Wr.Got{CS.AskOpen{b}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_ask.tag(t: Nat, s: String) -> Wr.Dec<CS.Ask>:
  match t:
    case 0n:
      read_take(read_fact(s))
    case 1n:
      read_clear(read_who(Wr.get_nat(s)))
    case 2n:
      read_recover(read_fact(s))
    case 3n:
      read_finish(read_fact(s))
    case 4n:
      read_cancel(read_fact(s))
    case 5n:
      read_resume(read_fact(s))
    case 6n:
      read_halt(read_fact(s))
    case 7n:
      read_edit(read_fact(s))
    case 8n:
      read_make(Wr.get_nat(s))
    case 9n:
      read_open(Wr.get_bool(s))
    case 10n+p:
      Wr.Bad{}

def read_ask.go(r: Wr.Dec<Nat>) -> Wr.Dec<CS.Ask>:
  match r:
    case Wr.Got{t, s}:
      read_ask.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_ask.end(whole: Bool, a: CS.Ask) -> Maybe<&2, CS.Ask>:
  match whole:
    case True{}:
      Some{a}
    case False{}:
      None{}

def read_ask.whole(r: Wr.Dec<CS.Ask>) -> Maybe<&2, CS.Ask>:
  match r:
    case Wr.Got{a, s}:
      read_ask.end(Wr.end(s), a)
    case Wr.Bad{}:
      None{}

def read_ask(s: String) -> Maybe<&2, CS.Ask>:
  read_ask.whole(read_ask.go(Wr.get_nat(s)))

def scale_opt(m: Maybe<&2, Nat>, +u: Nat) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      None{}
    case Some{n}:
      Some{Nat.mul(n, u)}

def scale_claim(cl: Maybe<&2, Cr.Claim>, +u: Nat) -> Maybe<&2, Cr.Claim>:
  match cl:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Cr.Claim{o, w}:
          Some{Cr.Claim{Nat.mul(o, u), w}}

def occ_of(cl: Maybe<&2, Cr.Claim>) -> Maybe<&2, Nat>:
  match cl:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Cr.Claim{o, w}:
          Some{o}

def plan_of(s: Cr.Sched, +u: Nat) -> CS.Plan:
  match s:
    case Cr.Once{d}:
      CS.POnce{}
    case Cr.Every{k}:
      CS.PEvery{Nat.mul(1n+k, u)}

def fact_of(j: Cr.Job, +u: Nat) -> CS.Fact:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      CS.Fact{st, plan_of(s, u), scale_opt(nx, u), k}

def claimed_of(j: Cr.Job) -> Bool:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      match cl:
        case None{}:
          False{}
        case Some{x}:
          True{}

def View() -> Type:
  Cr.Status & (CS.Next & (Nat & Maybe<&2, Cr.Claim>))

def view(j: Cr.Job, +u: Nat) -> View():
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      (st, (CronStore.next_of_spec(scale_opt(nx, u)), (k, scale_claim(cl, u))))

def claim_new(m: Maybe<&2, Nat>, +p: Nat) -> Maybe<&2, Cr.Claim>:
  match m:
    case None{}:
      None{}
    case Some{n}:
      Some{Cr.Claim{n, p}}

def took_view(t: CS.Took, j: Cr.Job, +p: Nat, +u: Nat) -> View():
  match t:
    case CS.Keep{}:
      view(j, u)
    case CS.Roll{n}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st, (n, (k, scale_claim(cl, u))))
    case CS.Claimed{n}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st, (n, (k, claim_new(scale_opt(nx, u), p))))

def claim_after(cleared: Bool, cl: Maybe<&2, Cr.Claim>) -> Maybe<&2, Cr.Claim>:
  match cleared:
    case True{}:
      None{}
    case False{}:
      cl

def who_of.pick(own: Bool, +p: Nat, +o: Nat, rs: List<&2, Nat>, dead: List<&2, Nat>) -> CS.Who:
  match own:
    case True{}:
      CS.Mine{Cr.has(p, rs)}
    case False{}:
      CS.Theirs{Cr.has(o, dead)}

def cleared_of(+p: Nat, +dead: List<&2, Nat>, j: Cr.Job) -> Bool:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      match cl:
        case None{}:
          False{}
        case Some{x}:
          match x:
            case Cr.Claim{oc, +o}:
              CronStore.clear_spec(who_of.pick(Nat.is_eq(o, p), p, o, rs, dead))

def back_view(b: CS.Back, cleared: Bool, j: Cr.Job, +u: Nat) -> View():
  match b:
    case CS.Kept{}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st, (CronStore.next_of_spec(scale_opt(nx, u)), (k, claim_after(cleared, scale_claim(cl, u)))))
    case CS.Interrupted{st2, m}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st2, (CronStore.next_of_spec(m), (k, claim_after(cleared, scale_claim(cl, u)))))
    case CS.Refire{}:
      match j:
        case Cr.Job{i, s, st, nx, k, +cl, rs, ss, h}:
          (Cr.Active{}, (CronStore.next_of_spec(occ_of(scale_claim(cl, u))), (k, claim_after(cleared, scale_claim(cl, u)))))

def ran_of(o: Cr.Out) -> Bool:
  match o:
    case Cr.Win{}:
      True{}
    case Cr.Loss{}:
      True{}
    case Cr.Skip{}:
      False{}

def failed_of(o: Cr.Out) -> Bool:
  match o:
    case Cr.Win{}:
      False{}
    case Cr.Loss{}:
      True{}
    case Cr.Skip{}:
      False{}

def fin_view(x: CS.Fin, j: Cr.Job, +u: Nat) -> View():
  match x:
    case CS.Untouched{}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st, (CronStore.next_of_spec(scale_opt(nx, u)), (k, None{})))
    case CS.Ran{st2, n, k2}:
      (st2, (n, (k2, None{})))
    case CS.Skipped{st2, n, k2}:
      (st2, (n, (k2, None{})))

def cut_view(x: CS.Cut, j: Cr.Job, +u: Nat) -> View():
  match x:
    case CS.Same{}:
      view(j, u)
    case CS.Cut{st2, m}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st2, (CronStore.next_of_spec(m), (k, scale_claim(cl, u))))

def again_view(x: CS.Again, j: Cr.Job, +u: Nat) -> View():
  match x:
    case CS.Resumed{st2, n, k2}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st2, (n, (k2, scale_claim(cl, u))))
    case CS.Ended{}:
      view(j, u)
    case CS.NotRecurring{}:
      view(j, u)

def runs_of(j: Cr.Job) -> List<&2, Nat>:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      rs

law cron_entry_answers:
  for +a: CS.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FC.ffi(spell_ask(a)) == spell_answer(a) : String}

law cron_entry_malformed_exact:
  for +s: String
  for no: {read_ask(s) == None{} : Maybe<&2, CS.Ask>}
  {FC.ffi(s) == SCon{'E', SCon{' ', "cron: malformed request"}} : String}

law cron_entry_example:
  {FC.ffi("0,0,1,6,1,10,0,F10,10,") == "2,1,16," : String} &
  {FC.ffi("3,0,1,6,1,10,7,TT50,") == "1,1,0,8," : String} &
  {FC.ffi("1,0,F") == "T" : String} &
  {FC.ffi("2,0,0,1,5,0,T") == "2," : String} &
  {FC.ffi("3,0,1,6,1,10,0,FF50,") == "2,0,1,56,0," : String} &
  {FC.ffi("4,3,0,0,0,") == "0," : String} &
  {FC.ffi("5,0,0,0,0,9,") == "2," : String} &
  {FC.ffi("5,1,2,0,7,9,") == "0,0,2,0," : String} &
  {read_ask("0,0,1,6,1,10,0,F10,10,x") == None{} : Maybe<&2, CS.Ask>} &
  {FC.ffi("0,0,1,6,1,10,0,F10,10,x") == "E cron: malformed request" : String}

law cron_entry_fits_example:
  exs a: CS.Ask
  {ask_fits(a) == True{} : Bool}

law cron_take_refines:
  for +v: Nat
  for +p: Nat
  for +c: Nat
  for +j: Cr.Job
  {took_view(CronStore.take_spec(fact_of(j, 1n+v), claimed_of(j), Nat.mul(c, 1n+v), Nat.mul(c, 1n+v)), j, p, 1n+v) == view(Cr.take(p, c, j), 1n+v) : View()}

law cron_recover_refines:
  for +v: Nat
  for +p: Nat
  for +dead: List<&2, Nat>
  for +j: Cr.Job
  for alive: {Cr.has(p, dead) == False{} : Bool}
  {back_view(CronStore.recover_spec(fact_of(j, 1n+v), cleared_of(p, dead, j)), cleared_of(p, dead, j), j, 1n+v) == view(Cr.recover(p, dead, j), 1n+v) : View()}

law cron_finish_refines:
  for +v: Nat
  for +p: Nat
  for +c: Nat
  for +o: Cr.Out
  for +x: Nat
  for +j: Cr.Job
  for run: {Cr.has(p, runs_of(j)) == True{} : Bool}
  for own: {Cr.Job.claim(j) == Some{Cr.Claim{x, p}} : Maybe<&2, Cr.Claim>}
  {fin_view(CronStore.finish_spec(1n+v, fact_of(j, 1n+v), ran_of(o), failed_of(o), Nat.mul(c, 1n+v)), j, 1n+v) == view(Cr.finish(p, c, o, j), 1n+v) : View()}

law cron_cancel_refines:
  for +v: Nat
  for +j: Cr.Job
  {cut_view(CronStore.cancel_spec(fact_of(j, 1n+v)), j, 1n+v) == view(Cr.cancel(j), 1n+v) : View()}

law cron_resume_refines:
  for +v: Nat
  for +c: Nat
  for +j: Cr.Job
  {again_view(CronStore.resume_spec(fact_of(j, 1n+v), Nat.mul(c, 1n+v)), j, 1n+v) == view(Cr.resume(c, j), 1n+v) : View()}

def live_spec(st: Cr.Status) -> Bool:
  match st:
    case Cr.Active{}:
      True{}
    case Cr.Paused{}:
      True{}
    case Cr.Finished{}:
      False{}
    case Cr.Cancelled{}:
      False{}

def live_fact_spec(f: CS.Fact) -> Bool:
  match f:
    case CS.Fact{st, p, nx, k}:
      live_spec(st)

def beat_spec(+s: Nat, r: CB.Row) -> Bool:
  match r:
    case CB.Row{s2, fl, hb, f}:
      Bool.and(Nat.is_eq(s2, s), Bool.and(hb, live_fact_spec(f)))

def no_beat_spec(+s: Nat, rs: List<&2, CB.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> t:
      Bool.and(Bool.not(beat_spec(s, r)), no_beat_spec(s, t))

def one_beat_spec(+s: Nat, rs: List<&2, CB.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> +t:
      Bool.and(Bool.or(Bool.not(beat_spec(s, r)), no_beat_spec(s, t)), one_beat_spec(s, t))

law cron_heartbeat_unique:
  for +s: Nat
  for +acts: List<&2, CB.Act>
  {one_beat_spec(s, CB.run(acts)) == True{} : Bool}
