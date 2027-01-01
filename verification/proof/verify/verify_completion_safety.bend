import Base
import ../../bend/verify.bend as V
import ../../bend/attack.bend as At
import ../../bend/strength.bend as St
import ../../spec/verified/verify.bend as S
import ../../spec/verified/attack.bend as SA
import ../../spec/verified/strength.bend as SS
import ../../laws/verify.bend as Verify
import ./base/label.bend as LL
import ./base/act.bend as LA
import ../base/logic/logic.bend as Logic
import ../attack/base/model.bend as AM
import ./verify_label_is_spec.bend as Label
import ./verify_refuted_check_fails.bend as Refuted
import ./verify_advance_verified_ends.bend as Ends
import ./verify_success_needs_every_check.bend as Needs

def new_checks(n: Nat) -> {Verify.sp_decisions(V.opens(n)) == List.replicate(V.Slot, n, V.Open{}) : List<&2, V.Slot>}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      %new_checks(p) : {V.Open{} <> Verify.sp_decisions(V.opens(p)) == V.Open{} <> _ : List<&2, V.Slot>}
      {==}

def assign(few: Bool, n: Nat, -rev: Nat, -xs: List<&2, V.Slot>, -claimed: Bool, -tries: Nat) -> {Verify.sp_projection(S.after(V.act.assign.fits(few, n, V.Acc{rev, xs, claimed, tries}))) == Bool.pick(Verify.CheckLedger, few, Verify.CheckLedger{1n+rev, List.replicate(V.Slot, n, V.Open{})}, Verify.CheckLedger{rev, Verify.sp_decisions(xs)}) : Verify.CheckLedger}:
  match few:
    case True{}:
      Equal.cong(List<&2, V.Slot>, Verify.CheckLedger, ys => Verify.CheckLedger{1n+rev, ys}, Verify.sp_decisions(V.opens(n)), List.replicate(V.Slot, n, V.Open{}), new_checks(n))
    case False{}:
      {==}

def written(r: Maybe<&2, List<&2, V.Slot>>, xs: List<&2, V.Slot>) -> List<&2, V.Slot>:
  match r:
    case None{}:
      xs
    case Some{ys}:
      ys

def written_cons(r: Maybe<&2, List<&2, V.Slot>>, -h: V.Slot, -t: List<&2, V.Slot>) -> {written(V.put.cons(h, r), h <> t) == h <> written(r, t) : List<&2, V.Slot>}:
  match r:
    case None{}:
      {==}
    case Some{ys}:
      {==}

def overwrite(+i: Nat, +s: V.Slot, xs: List<&2, V.Slot>) -> {Verify.sp_decisions(written(V.put(i, s, xs), xs)) == Verify.sp_overwrite(Verify.sp_decisions(xs), i, Verify.sp_decisive(s)) : List<&2, V.Slot>}:
  match i xs:
    case 0n Nil{}:
      {==}
    case 0n h <> t:
      {==}
    case 1n+p Nil{}:
      {==}
    case 1n+p h <> +t:
      %overwrite(p, s, t) : {Verify.sp_decisions(written(V.put.cons(h, V.put(p, s, t)), h <> t)) == Verify.sp_decisive(h) <> _ : List<&2, V.Slot>}
      Equal.cong(List<&2, V.Slot>, List<&2, V.Slot>, Verify.sp_decisions, written(V.put.cons(h, V.put(p, s, t)), h <> t), h <> written(V.put(p, s, t), t), written_cons(V.put(p, s, t), h, t))

def put(r: Maybe<&2, List<&2, V.Slot>>, -rev: Nat, -xs: List<&2, V.Slot>, -claimed: Bool, -tries: Nat) -> {Verify.sp_projection(S.after(V.act.put(r, rev, xs, claimed, tries))) == Verify.CheckLedger{rev, Verify.sp_decisions(written(r, xs))} : Verify.CheckLedger}:
  match r:
    case None{}:
      {==}
    case Some{ys}:
      {==}

def stamp(same: Bool, +i: Nat, +s: V.Slot, -rev: Nat, +xs: List<&2, V.Slot>, -claimed: Bool, -tries: Nat) -> {Verify.sp_projection(S.after(V.act.stamp(same, i, s, rev, xs, claimed, tries))) == Bool.pick(Verify.CheckLedger, same, Verify.CheckLedger{rev, Verify.sp_overwrite(Verify.sp_decisions(xs), i, Verify.sp_decisive(s))}, Verify.CheckLedger{rev, Verify.sp_decisions(xs)}) : Verify.CheckLedger}:
  match same:
    case False{}:
      {==}
    case True{}:
      %overwrite(i, s, xs) : {Verify.sp_projection(S.after(V.act.put(V.put(i, s, xs), rev, xs, claimed, tries))) == Verify.CheckLedger{rev, _} : Verify.CheckLedger}
      put(V.put(i, s, xs), rev, xs, claimed, tries)

def apply(a: V.Acc, op: V.Op, who: V.Actor) -> {Verify.sp_projection(S.after(V.act(who, op, a))) == Verify.sp_update(Verify.sp_projection(a), who, op) : Verify.CheckLedger}:
  match a:
    case V.Acc{rev, xs, claimed, tries}:
      match op:
        case V.Assign{+n}:
          match who:
            case V.Owner{}:
              assign(Nat.is_le(n, 64n), n, rev, xs, claimed, tries)
            case V.Worker{}:
              {==}
            case V.Verifier{}:
              {==}
        case V.Claim{}:
          {==}
        case V.Record{of, i, v, at}:
          match who:
            case V.Owner{}:
              {==}
            case V.Worker{}:
              {==}
            case V.Verifier{}:
              stamp(Nat.is_eq(of, rev), i, V.Judged{v, at}, rev, xs, claimed, tries)

def reopen_stamp(v: V.Verdict, same: Bool, -at: Nat) -> {Verify.sp_decisive(V.reopen.pick(Bool.and(V.retry(v), same), V.Judged{v, at})) == Verify.sp_decisive(V.Judged{v, at}) : V.Slot}:
  match v:
    case V.Confirmed{}:
      {==}
    case V.Refuted{}:
      {==}
    case V.Broken{}:
      match same:
        case True{}:
          {==}
        case False{}:
          {==}
    case V.Unjudged{}:
      match same:
        case True{}:
          {==}
        case False{}:
          {==}

def reopen_one(now: Nat, s: V.Slot) -> {Verify.sp_decisive(V.reopen.pick(V.again(now, s), s)) == Verify.sp_decisive(s) : V.Slot}:
  match s:
    case V.Open{}:
      {==}
    case V.Judged{v, at}:
      reopen_stamp(v, Nat.is_eq(at, now), at)

def reopen(+now: Nat, xs: List<&2, V.Slot>) -> {Verify.sp_decisions(V.reopen(now, xs)) == Verify.sp_decisions(xs) : List<&2, V.Slot>}:
  match xs:
    case Nil{}:
      {==}
    case h <> t:
      %reopen(now, t) : {Verify.sp_decisions(V.reopen(now, h <> t)) == Verify.sp_decisive(h) <> _ : List<&2, V.Slot>}
      %reopen_one(now, h) : {Verify.sp_decisions(V.reopen(now, h <> t)) == _ <> Verify.sp_decisions(V.reopen(now, t)) : List<&2, V.Slot>}
      {==}

def settled(any: Bool, room: Bool, now: Nat, -rev: Nat, xs: List<&2, V.Slot>, -tries: Nat) -> {Verify.sp_projection(S.stepped(V.settle.open(any, room, now, rev, xs, tries))) == Verify.CheckLedger{rev, Verify.sp_decisions(xs)} : Verify.CheckLedger}:
  match any:
    case False{}:
      {==}
    case True{}:
      match room:
        case True{}:
          %reopen(now, xs) : {Verify.CheckLedger{rev, Verify.sp_decisions(V.reopen(now, xs))} == Verify.CheckLedger{rev, _} : Verify.CheckLedger}
          {==}
        case False{}:
          {==}

def failed(room: Bool, -rev: Nat, -xs: List<&2, V.Slot>, -tries: Nat) -> {Verify.sp_projection(S.stepped(V.settle.failed(room, rev, xs, tries))) == Verify.CheckLedger{rev, Verify.sp_decisions(xs)} : Verify.CheckLedger}:
  match room:
    case False{}:
      {==}
    case True{}:
      {==}

def settle(l: V.Label, now: Nat, cap: Nat, -rev: Nat, +xs: List<&2, V.Slot>, tries: Nat) -> {Verify.sp_projection(S.stepped(V.settle(l, now, cap, rev, xs, tries))) == Verify.CheckLedger{rev, Verify.sp_decisions(xs)} : Verify.CheckLedger}:
  match l:
    case V.Verified{}:
      {==}
    case V.Passed{}:
      {==}
    case V.Failed{}:
      failed(Nat.is_lt(tries, cap), rev, xs, tries)
    case V.Unverified{}:
      settled(V.some(xs), Nat.is_lt(tries, cap), now, rev, xs, tries)

def advance(due: Maybe<&2, Nat>, +now: Nat, cap: Nat, -rev: Nat, +xs: List<&2, V.Slot>, tries: Nat) -> {Verify.sp_projection(S.stepped(V.advance.go(False{}, due, now, cap, rev, xs, tries))) == Verify.CheckLedger{rev, Verify.sp_decisions(xs)} : Verify.CheckLedger}:
  match due:
    case None{}:
      settle(V.label(False{}, now, xs), now, cap, rev, xs, tries)
    case Some{i}:
      {==}

def trim(n: Nat, b: Verify.CheckLedger) -> Verify.CheckLedger:
  match b:
    case Verify.CheckLedger{rev, xs}:
      Verify.CheckLedger{rev, List.take(&2, V.Slot, xs, n)}

def take(xs: List<&2, V.Slot>, n: Nat) -> {Verify.sp_decisions(List.take(&2, V.Slot, xs, n)) == List.take(&2, V.Slot, Verify.sp_decisions(xs), n) : List<&2, V.Slot>}:
  match xs n:
    case Nil{} _:
      {==}
    case h <> t 0n:
      {==}
    case h <> t 1n+p:
      %take(t, p) : {Verify.sp_decisions(List.take(&2, V.Slot, h <> t, 1n+p)) == Verify.sp_decisive(h) <> _ : List<&2, V.Slot>}
      {==}

def keep(n: Nat, a: V.Acc) -> {Verify.sp_projection(Verify.keep_checks(n, a)) == trim(n, Verify.sp_projection(a)) : Verify.CheckLedger}:
  match a:
    case V.Acc{rev, xs, claimed, tries}:
      %take(xs, n) : {Verify.CheckLedger{rev, Verify.sp_decisions(List.take(&2, V.Slot, xs, n))} == Verify.CheckLedger{rev, _} : Verify.CheckLedger}
      {==}

def prefix(xs: List<&2, V.Slot>, +bad: Bool, +now: Nat) -> {List.take(&2, V.Slot, Verify.sp_decisions(Verify.claim_slots(bad, now, xs)), List.length(&2, V.Slot, xs)) == Verify.sp_decisions(xs) : List<&2, V.Slot>}:
  match xs bad:
    case Nil{} False{}:
      {==}
    case Nil{} True{}:
      {==}
    case h <> t False{}:
      %prefix(t, False{}, now) : {List.take(&2, V.Slot, Verify.sp_decisions(h <> t), List.length(&2, V.Slot, h <> t)) == Verify.sp_decisive(h) <> _ : List<&2, V.Slot>}
      {==}
    case h <> t True{}:
      %prefix(t, True{}, now) : {List.take(&2, V.Slot, Verify.sp_decisions(Verify.claim_slots(True{}, now, h <> t)), List.length(&2, V.Slot, h <> t)) == Verify.sp_decisive(h) <> _ : List<&2, V.Slot>}
      {==}

def unchanged(claimed: Bool, +now: Nat, cap: Nat, -rev: Nat, +xs: List<&2, V.Slot>, tries: Nat) -> {Verify.sp_projection(S.stepped(V.advance(False{}, now, cap, V.Acc{rev, xs, claimed, tries}))) == Verify.CheckLedger{rev, Verify.sp_decisions(xs)} : Verify.CheckLedger}:
  match claimed:
    case False{}:
      {==}
    case True{}:
      advance(V.due(now, xs, 0n), now, cap, rev, xs, tries)

def step(a: V.Acc, +now: Nat, +cap: Nat, +bad: Bool) -> {Verify.sp_projection(Verify.step_checks(now, cap, bad, a)) == Verify.sp_projection(a) : Verify.CheckLedger}:
  match a:
    case V.Acc{rev, +xs, +claimed, +tries}:
      %prefix(xs, bad, now) : {Verify.sp_projection(Verify.step_checks(now, cap, bad, V.Acc{rev, xs, claimed, tries})) == Verify.CheckLedger{rev, _} : Verify.CheckLedger}
      %unchanged(claimed, now, cap, rev, Verify.claim_slots(bad, now, xs), tries) : {Verify.sp_projection(Verify.step_checks(now, cap, bad, V.Acc{rev, xs, claimed, tries})) == trim(List.length(&2, V.Slot, xs), _) : Verify.CheckLedger}
      keep(List.length(&2, V.Slot, xs), S.stepped(V.advance(False{}, now, cap, V.Acc{rev, Verify.claim_slots(bad, now, xs), claimed, tries})))

def history_eq(h: Verify.CheckHistory) -> {Verify.sp_projection(Verify.replay_checks(h)) == Verify.sp_ledger(h) : Verify.CheckLedger}:
  match h:
    case Verify.StartChecks{rev}:
      {==}
    case Verify.ApplyCheck{+past, who, op}:
      %history_eq(past) : {Verify.sp_projection(S.after(V.act(who, op, Verify.replay_checks(past)))) == Verify.sp_update(_, who, op) : Verify.CheckLedger}
      apply(Verify.replay_checks(past), op, who)
    case Verify.AdvanceChecks{+past, now, cap, bad}:
      %history_eq(past) : {Verify.sp_projection(Verify.step_checks(now, cap, bad, Verify.replay_checks(past))) == _ : Verify.CheckLedger}
      step(Verify.replay_checks(past), now, cap, bad)

def iff(a: Bool, b: Bool, ab: {a == True{} : Bool} -> {b == True{} : Bool}, ba: {b == True{} : Bool} -> {a == True{} : Bool}) -> {a == b : Bool}:
  match a b:
    case False{} False{}:
      {==}
    case False{} True{}:
      ba({==})
    case True{} False{}:
      Equal.sym(Bool, False{}, True{}, ab({==}))
    case True{} True{}:
      {==}

def sound(x: V.Action, +now: Nat, cap: Nat, +a: V.Acc, said: {S.action(V.advance(False{}, now, cap, a)) == x : V.Action}, +ok: {Verify.sp_end_success(x) == True{} : Bool}) -> {Verify.sp_succeeds(S.label(False{}, now, S.slots(a))) == True{} : Bool}:
  match x:
    case V.Rest{}:
      Logic.absurd({Verify.sp_succeeds(S.label(False{}, now, S.slots(a))) == True{} : Bool}, ok)
    case V.Run{i}:
      Logic.absurd({Verify.sp_succeeds(S.label(False{}, now, S.slots(a))) == True{} : Bool}, ok)
    case V.Return{}:
      Logic.absurd({Verify.sp_succeeds(S.label(False{}, now, S.slots(a))) == True{} : Bool}, ok)
    case V.End{+l}:
      LA.va.ok_of(S.label(False{}, now, S.slots(a)), l, Verify.verify_success_needs_every_check(False{}, now, cap, a, l, ok, said), ok)

def complete(+now: Nat, cap: Nat, rev: Nat, +xs: List<&2, V.Slot>, tries: Nat, +ok: {Verify.sp_succeeds(S.label(False{}, now, xs)) == True{} : Bool}) -> {Verify.sp_end_success(S.action(V.advance(False{}, now, cap, V.Acc{rev, xs, True{}, tries}))) == True{} : Bool}:
  %Equal.sym(V.Action & V.Acc, V.advance(False{}, now, cap, V.Acc{rev, xs, True{}, tries}), (V.End{S.label(False{}, now, xs)}, V.Acc{rev, xs, False{}, 0n}), Verify.verify_advance_verified_ends(False{}, now, cap, rev, xs, tries, S.label(False{}, now, xs), ok, {==})) : {Verify.sp_end_success(S.action(_)) == True{} : Bool}
  ok

def accepts(+now: Nat, +cap: Nat, +rev: Nat, +xs: List<&2, V.Slot>, +tries: Nat) -> {Verify.sp_end_success(S.action(V.advance(False{}, now, cap, V.Acc{rev, xs, True{}, tries}))) == Verify.sp_succeeds(V.label(False{}, now, xs)) : Bool}:
  %Equal.sym(V.Label, V.label(False{}, now, xs), S.label(False{}, now, xs), Verify.verify_label_is_spec(False{}, now, xs)) : {Verify.sp_end_success(S.action(V.advance(False{}, now, cap, V.Acc{rev, xs, True{}, tries}))) == Verify.sp_succeeds(_) : Bool}
  +a = {V.Acc{rev, xs, True{}, tries} : V.Acc}
  iff(Verify.sp_end_success(S.action(V.advance(False{}, now, cap, a))), Verify.sp_succeeds(S.label(False{}, now, xs)), ok => sound(S.action(V.advance(False{}, now, cap, a)), now, cap, a, {==}, ok), ok => complete(now, cap, rev, xs, tries, ok))

def Votes(now: Nat, s: V.Slot) -> Type:
  {S.confirms(now, s) == S.confirms(now, Verify.sp_decisive(s)) : Bool} & {S.refutes(now, s) == S.refutes(now, Verify.sp_decisive(s)) : Bool}

def Counts(now: Nat, xs: List<&2, V.Slot>) -> Type:
  {S.confirmed(now, xs) == S.confirmed(now, Verify.sp_decisions(xs)) : Nat} & {S.refuted(now, xs) == S.refuted(now, Verify.sp_decisions(xs)) : Nat} & {List.length(&2, V.Slot, xs) == List.length(&2, V.Slot, Verify.sp_decisions(xs)) : Nat}

def vote(-now: Nat, s: V.Slot) -> Votes(now, s):
  match s:
    case V.Open{}:
      ({==}, {==})
    case V.Judged{v, at}:
      match v:
        case V.Confirmed{}:
          ({==}, {==})
        case V.Refuted{}:
          ({==}, {==})
        case V.Broken{}:
          ({==}, {==})
        case V.Unjudged{}:
          ({==}, {==})

def add_vote(-now: Nat, -h: V.Slot, -t: List<&2, V.Slot>, v: Votes(now, h), c: Counts(now, t)) -> Counts(now, h <> t):
  (yes, no) = v
  (good, rest) = c
  (bad, size) = rest
  y = Equal.cong(Bool, Nat, b => Nat.add(S.bit(b), S.confirmed(now, t)), S.confirms(now, h), S.confirms(now, Verify.sp_decisive(h)), yes)
  n = Equal.cong(Bool, Nat, b => Nat.add(S.bit(b), S.refuted(now, t)), S.refutes(now, h), S.refutes(now, Verify.sp_decisive(h)), no)
  %good : ({S.confirmed(now, h <> t) == Nat.add(S.bit(S.confirms(now, Verify.sp_decisive(h))), _) : Nat} & {S.refuted(now, h <> t) == S.refuted(now, Verify.sp_decisions(h <> t)) : Nat} & {List.length(&2, V.Slot, h <> t) == List.length(&2, V.Slot, Verify.sp_decisions(h <> t)) : Nat})
  %bad : ({S.confirmed(now, h <> t) == Nat.add(S.bit(S.confirms(now, Verify.sp_decisive(h))), S.confirmed(now, t)) : Nat} & {S.refuted(now, h <> t) == Nat.add(S.bit(S.refutes(now, Verify.sp_decisive(h))), _) : Nat} & {List.length(&2, V.Slot, h <> t) == List.length(&2, V.Slot, Verify.sp_decisions(h <> t)) : Nat})
  (y, (n, Equal.cong(Nat, Nat, k => 1n+k, List.length(&2, V.Slot, t), List.length(&2, V.Slot, Verify.sp_decisions(t)), size)))

def counts(-now: Nat, xs: List<&2, V.Slot>) -> Counts(now, xs):
  match xs:
    case Nil{}:
      ({==}, ({==}, {==}))
    case h <> t:
      add_vote(now, h, t, vote(now, h), counts(now, t))

def checked(+now: Nat, +xs: List<&2, V.Slot>, c: Counts(now, xs)) -> {V.label(False{}, now, xs) == S.label(False{}, now, Verify.sp_decisions(xs)) : V.Label}:
  (good, rest) = c
  (bad, size) = rest
  %good : {V.label(False{}, now, xs) == S.label.of(False{}, S.refuted(now, Verify.sp_decisions(xs)), _, List.length(&2, V.Slot, Verify.sp_decisions(xs))) : V.Label}
  %bad : {V.label(False{}, now, xs) == S.label.of(False{}, _, S.confirmed(now, xs), List.length(&2, V.Slot, Verify.sp_decisions(xs))) : V.Label}
  %size : {V.label(False{}, now, xs) == S.label.of(False{}, S.refuted(now, xs), S.confirmed(now, xs), _) : V.Label}
  Verify.verify_label_is_spec(False{}, now, xs)

def same_exit(all: Bool, -base: Nat, -now: Nat, -xs: List<&2, V.Slot>, -gs: List<&2, St.Gauge>, -os: List<&2, At.Outcome>, size: {List.length(&2, V.Slot, xs) == List.length(&2, V.Slot, Verify.sp_decisions(xs)) : Nat}) -> {SA.exit.all(all, base, now, xs, gs, os) == SA.exit.all(all, base, now, Verify.sp_decisions(xs), gs, os) : Nat}:
  match all:
    case False{}:
      {==}
    case True{}:
      Equal.cong(Nat, Nat, n => SS.exit.cert(Bool.or(Nat.is_eq(n, 0n), SA.certified(now, gs, os)), base), List.length(&2, V.Slot, xs), List.length(&2, V.Slot, Verify.sp_decisions(xs)), size)

def exit_eq(+base: Nat, +now: Nat, +xs: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>, good: {S.confirmed(now, xs) == S.confirmed(now, Verify.sp_decisions(xs)) : Nat}, +size: {List.length(&2, V.Slot, xs) == List.length(&2, V.Slot, Verify.sp_decisions(xs)) : Nat}) -> {At.exit(base, now, xs, gs, os) == SA.exit(base, now, Verify.sp_decisions(xs), gs, os) : Nat}:
  %same_exit(S.all_confirmed(now, Verify.sp_decisions(xs)), base, now, xs, gs, os, size) : {At.exit(base, now, xs, gs, os) == _ : Nat}
  %good : {At.exit(base, now, xs, gs, os) == SA.exit.all(Nat.is_eq(_, List.length(&2, V.Slot, Verify.sp_decisions(xs))), base, now, xs, gs, os) : Nat}
  %size : {At.exit(base, now, xs, gs, os) == SA.exit.all(Nat.is_eq(S.confirmed(now, xs), _), base, now, xs, gs, os) : Nat}
  AM.am.exit(base, now, xs, gs, os)

def exit(+base: Nat, +now: Nat, +xs: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>, c: Counts(now, xs)) -> {At.exit(base, now, xs, gs, os) == SA.exit(base, now, Verify.sp_decisions(xs), gs, os) : Nat}:
  (good, rest) = c
  (bad, size) = rest
  exit_eq(base, now, xs, gs, os, good, size)

def result(+rev: Nat, +xs: List<&2, V.Slot>, +now: Nat, tries: Nat, cap: Nat, -base: Nat, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>, -l: V.Label, -code: Nat, label_eq: {V.label(False{}, now, xs) == l : V.Label}, exit_eq: {At.exit(base, now, xs, gs, os) == code : Nat}) -> {Verify.check_completion(rev, xs, now, tries, cap, base, gs, os) == Verify.Completion{rev, Verify.sp_succeeds(l), l, SA.label(l, now, gs, os), code} : Verify.Completion}:
  %exit_eq : {Verify.check_completion(rev, xs, now, tries, cap, base, gs, os) == Verify.Completion{rev, Verify.sp_succeeds(l), l, SA.label(l, now, gs, os), _} : Verify.Completion}
  %label_eq : {Verify.check_completion(rev, xs, now, tries, cap, base, gs, os) == Verify.Completion{rev, Verify.sp_succeeds(_), _, SA.label(_, now, gs, os), At.exit(base, now, xs, gs, os)} : Verify.Completion}
  %AM.am.label(V.label(False{}, now, xs), now, gs, os) : {Verify.check_completion(rev, xs, now, tries, cap, base, gs, os) == Verify.Completion{rev, Verify.sp_succeeds(V.label(False{}, now, xs)), V.label(False{}, now, xs), _, At.exit(base, now, xs, gs, os)} : Verify.Completion}
  %accepts(now, cap, rev, xs, tries) : {Verify.check_completion(rev, xs, now, tries, cap, base, gs, os) == Verify.Completion{rev, _, V.label(False{}, now, xs), At.label(V.label(False{}, now, xs), now, gs, os), At.exit(base, now, xs, gs, os)} : Verify.Completion}
  {==}

def veto_exit(+now: Nat, base: Nat, +xs: List<&2, V.Slot>, -gs: List<&2, St.Gauge>, -os: List<&2, At.Outcome>) -> {At.exit(base, now, Verify.claim_slots(True{}, now, xs), gs, os) == Nat.max(base, 1n) : Nat}:
  %LL.vl.holds_around(now, xs, V.Judged{V.Refuted{}, now}, Nil{}, {==}) : {At.exit.held(_, base, now, Verify.claim_slots(True{}, now, xs), gs, os) == Nat.max(base, 1n) : Nat}
  LL.vl.exit(False{}, base)

def report(a: V.Acc, +now: Nat, tries: Nat, cap: Nat, bad: Bool, base: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, At.Outcome>) -> {Verify.check_completion(S.rev(a), Verify.claim_slots(bad, now, S.slots(a)), now, tries, cap, base, gs, os) == Verify.sp_completion(Verify.sp_projection(a), bad, now, base, gs, os) : Verify.Completion}:
  match a:
    case V.Acc{rev, +xs, claimed, past}:
      match bad:
        case False{}:
          result(rev, xs, now, tries, cap, base, gs, os, S.label(False{}, now, Verify.sp_decisions(xs)), SA.exit(base, now, Verify.sp_decisions(xs), gs, os), checked(now, xs, counts(now, xs)), exit(base, now, xs, gs, os, counts(now, xs)))
        case True{}:
          result(rev, Verify.claim_slots(True{}, now, xs), now, tries, cap, base, gs, os, V.Failed{}, Nat.max(base, 1n), Verify.verify_refuted_check_fails(False{}, now, xs, Nil{}), veto_exit(now, base, xs, gs, os))

def Verify.verify_completion_safety(history, now, tries, cap, counterexample, base, gs, os):
  %history_eq(history) : ({Verify.sp_projection(Verify.replay_checks(history)) == _ : Verify.CheckLedger} & {Verify.check_completion(S.rev(Verify.replay_checks(history)), Verify.claim_slots(counterexample, now, S.slots(Verify.replay_checks(history))), now, tries, cap, base, gs, os) == Verify.sp_completion(_, counterexample, now, base, gs, os) : Verify.Completion})
  ({==}, report(Verify.replay_checks(history), now, tries, cap, counterexample, base, gs, os))
