import Base
import ../bend/once.bend as O
import ../bend/ffi_once.bend as FO
import ../bend/wire.bend as Wr
import ../bend/tool_call.bend as Tc
import ../spec/once/life.bend as S
import ./base.bend as LawsBase

def on_spell_rec(r: O.Rec, rest: String) -> String:
  match r:
    case O.Intended{}:
      Wr.put_nat(0n, rest)
    case O.Started{}:
      Wr.put_nat(1n, rest)
    case O.Finished{}:
      Wr.put_nat(2n, rest)
    case O.Unknown{}:
      Wr.put_nat(3n, rest)
    case O.Unstarted{}:
      Wr.put_nat(4n, rest)

def on_spell_mode(m: O.Mode, rest: String) -> String:
  match m:
    case O.Resume{}:
      Wr.put_nat(0n, rest)
    case O.Stop{}:
      Wr.put_nat(1n, rest)

def on_spell_dedup(d: O.Dedup, rest: String) -> String:
  match d:
    case O.Undeclared{}:
      Wr.put_nat(0n, rest)
    case O.Lasting{}:
      Wr.put_nat(1n, rest)

def on_spell_policy(p: O.Policy, rest: String) -> String:
  match p:
    case O.Never{}:
      Wr.put_nat(0n, rest)
    case O.Safe{}:
      Wr.put_nat(1n, rest)
    case O.Keyed{d, cap}:
      Wr.put_nat(2n, Wr.put_nat(cap, on_spell_dedup(d, rest)))

def on_spell_seen(s: O.Seen, rest: String) -> String:
  match s:
    case O.Dark{}:
      Wr.put_nat(0n, rest)
    case O.Landed{}:
      Wr.put_nat(1n, rest)
    case O.Clean{}:
      Wr.put_nat(2n, rest)

def on_spell(e: FO.Ev) -> String:
  match e:
    case FO.Note{r}:
      Wr.put_nat(0n, on_spell_rec(r, ""))
    case FO.Ask{m, p, s}:
      Wr.put_nat(1n, on_spell_mode(m, on_spell_policy(p, on_spell_seen(s, ""))))

def on_spell_life(l: O.Life) -> String:
  match l:
    case O.Absent{}:
      "0,"
    case O.Pending{}:
      "1,"
    case O.Running{again}:
      SCon{'2', SCon{',', Wr.put_nat(again, "")}}
    case O.Ran{}:
      "3,"
    case O.Unsure{}:
      "4,"
    case O.Void{}:
      "5,"

def on_spell_verdict(v: O.Verdict) -> String:
  match v:
    case O.Skip{}:
      "0,"
    case O.Launch{}:
      "1,"
    case O.Adopt{}:
      "2,"
    case O.Interrupt{}:
      "3,"
    case O.Abandon{}:
      "4,"
    case O.Settled{}:
      "5,"

def on_spell_key(scope: String, id: String) -> String:
  Wr.put_str(scope, Wr.put_str(id, ""))

def on_state(r: FO.St & String) -> FO.St:
  (s, x) = r
  s

def on_reply(r: FO.St & String) -> String:
  (s, x) = r
  x

def on_opened() -> FO.St:
  on_state(FO.open(""))

def on_replies(es: List<&2, FO.Ev>, +st: FO.St) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      on_reply(FO.step(st, on_spell(e))) <> on_replies(rest, on_state(FO.step(st, on_spell(e))))

def on_spec(es: List<&2, FO.Ev>, +j: List<&2, O.Rec>) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case FO.Note{+r}:
          on_spell_life(S.life_spec(List.append(&2, O.Rec, j, [r]))) <> on_spec(rest, List.append(&2, O.Rec, j, [r]))
        case FO.Ask{m, p, s}:
          on_spell_verdict(S.verdict_spec(S.life_spec(j), s, m, p)) <> on_spec(rest, j)

def on_fit.policy(p: O.Policy) -> Bool:
  match p:
    case O.Never{}:
      True{}
    case O.Safe{}:
      True{}
    case O.Keyed{d, cap}:
      LawsBase.wire_fits(cap)

def on_fit.ev(e: FO.Ev) -> Bool:
  match e:
    case FO.Note{r}:
      True{}
    case FO.Ask{m, p, s}:
      on_fit.policy(p)

def on_fit(es: List<&2, FO.Ev>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(on_fit.ev(e), on_fit(rest))

def wd_answer(v: O.Verdict, +l: O.Life, n: Nat, k: Nat, e: Nat, x: Nat) -> S.World:
  match v:
    case O.Skip{}:
      S.Wd{l, False{}, False{}, n, k, e, x}
    case O.Launch{}:
      S.Wd{O.life.step(l, O.Started{}), True{}, False{}, 1n+n, k, e, S.late_add(S.settled(l), x)}
    case O.Adopt{}:
      S.Wd{O.life.step(l, O.Finished{}), False{}, False{}, n, k, 1n+e, x}
    case O.Interrupt{}:
      S.Wd{O.life.step(l, O.Unknown{}), False{}, False{}, n, k, 1n+e, x}
    case O.Abandon{}:
      S.Wd{O.life.step(l, O.Unstarted{}), False{}, False{}, n, k, 1n+e, x}
    case O.Settled{}:
      S.Wd{l, False{}, False{}, n, k, e, x}

def wd_tick(live: Bool, +l: O.Life, hit: Bool, n: Nat, +k: Nat, e: Nat, x: Nat, m: O.Mode, look: Bool, p: O.Policy) -> S.World:
  match live:
    case True{}:
      S.Wd{l, True{}, hit, n, k, e, x}
    case False{}:
      wd_answer(O.recover(l, S.seen(look, k), m, p), l, n, k, e, x)

def wd_land(live: Bool, hit: Bool, l: O.Life, n: Nat, k: Nat, e: Nat, x: Nat) -> S.World:
  match live hit:
    case True{} False{}:
      S.Wd{l, True{}, True{}, n, 1n+k, e, x}
    case True{} True{}:
      S.Wd{l, True{}, True{}, n, k, e, x}
    case False{} h:
      S.Wd{l, False{}, h, n, k, e, x}

def wd_end.lands(hit: Bool, k: Nat) -> Nat:
  match hit:
    case True{}:
      k
    case False{}:
      1n+k

def wd_end(live: Bool, l: O.Life, hit: Bool, n: Nat, k: Nat, e: Nat, x: Nat) -> S.World:
  match live:
    case True{}:
      S.Wd{O.life.step(l, O.Finished{}), False{}, False{}, n, wd_end.lands(hit, k), 1n+e, x}
    case False{}:
      S.Wd{l, False{}, hit, n, k, e, x}

def wd_step(w: S.World, e: S.Ev, p: O.Policy) -> S.World:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      match e:
        case S.Mean{}:
          S.Wd{O.life.step(l, O.Intended{}), live, hit, n, k, d, x}
        case S.Tick{m, look}:
          wd_tick(live, l, hit, n, k, d, x, m, look, p)
        case S.Land{}:
          wd_land(live, hit, l, n, k, d, x)
        case S.End{}:
          wd_end(live, l, hit, n, k, d, x)
        case S.Crash{}:
          S.Wd{l, False{}, False{}, n, k, d, x}

def wd_run(es: List<&2, S.Ev>, w: S.World, +p: O.Policy) -> S.World:
  match es:
    case Nil{}:
      w
    case e <> rest:
      wd_run(rest, wd_step(w, e, p), p)

def wd_waits(w: S.World) -> Bool:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      match l:
        case O.Absent{}:
          False{}
        case O.Pending{}:
          Bool.not(live)
        case O.Running{again}:
          False{}
        case O.Ran{}:
          False{}
        case O.Unsure{}:
          False{}
        case O.Void{}:
          False{}

def wd_cut(w: S.World) -> Bool:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      match l:
        case O.Absent{}:
          False{}
        case O.Pending{}:
          False{}
        case O.Running{again}:
          Bool.not(live)
        case O.Ran{}:
          False{}
        case O.Unsure{}:
          False{}
        case O.Void{}:
          False{}

def wd_live(w: S.World) -> Bool:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      live

def wd_lost(w: S.World) -> Bool:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      match l:
        case O.Absent{}:
          False{}
        case O.Pending{}:
          False{}
        case O.Running{again}:
          False{}
        case O.Ran{}:
          False{}
        case O.Unsure{}:
          True{}
        case O.Void{}:
          False{}

def wd_closed(w: S.World) -> Bool:
  match w:
    case S.Wd{l, live, hit, n, k, d, x}:
      match l:
        case O.Absent{}:
          True{}
        case O.Pending{}:
          False{}
        case O.Running{again}:
          False{}
        case O.Ran{}:
          True{}
        case O.Unsure{}:
          True{}
        case O.Void{}:
          True{}

def wd_told(es: List<&2, S.Ev>, +w: S.World, +p: O.Policy) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case S.Mean{}:
          wd_told(rest, wd_step(w, S.Mean{}, p), p)
        case S.Tick{+m, +look}:
          Nat.add(S.told(wd_live(w), O.recover(S.life(w), S.seen(look, S.lands(w)), m, p)), wd_told(rest, wd_step(w, S.Tick{m, look}, p), p))
        case S.Land{}:
          wd_told(rest, wd_step(w, S.Land{}, p), p)
        case S.End{}:
          wd_told(rest, wd_step(w, S.End{}, p), p)
        case S.Crash{}:
          wd_told(rest, wd_step(w, S.Crash{}, p), p)

def on_policy(r: Tc.Replay) -> O.Policy:
  match r:
    case Tc.Safe{}:
      O.Safe{}
    case Tc.Unsafe{}:
      O.Never{}

def on_both(a: Tc.Replay, b: Tc.Replay) -> O.Policy:
  match a:
    case Tc.Safe{}:
      on_policy(b)
    case Tc.Unsafe{}:
      O.Never{}

def on_go.launch(begun: Bool) -> Tc.Go:
  match begun:
    case True{}:
      Tc.Rerun{}
    case False{}:
      Tc.Run{}

def on_go(begun: Bool, v: O.Verdict) -> Tc.Go:
  match v:
    case O.Skip{}:
      Tc.Missing{}
    case O.Launch{}:
      on_go.launch(begun)
    case O.Adopt{}:
      Tc.Missing{}
    case O.Interrupt{}:
      Tc.Interrupted{}
    case O.Abandon{}:
      Tc.Abandoned{}
    case O.Settled{}:
      Tc.Missing{}

def on_read_rec.tag(n: Nat, s: String) -> Wr.Dec<O.Rec>:
  match n:
    case 0n:
      Wr.Got{O.Intended{}, s}
    case 1n:
      Wr.Got{O.Started{}, s}
    case 2n:
      Wr.Got{O.Finished{}, s}
    case 3n:
      Wr.Got{O.Unknown{}, s}
    case 4n:
      Wr.Got{O.Unstarted{}, s}
    case 5n+p:
      Wr.Bad{}

def on_read_rec(r: Wr.Dec<Nat>) -> Wr.Dec<O.Rec>:
  match r:
    case Wr.Got{n, s}:
      on_read_rec.tag(n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read_mode.tag(n: Nat, s: String) -> Wr.Dec<O.Mode>:
  match n:
    case 0n:
      Wr.Got{O.Resume{}, s}
    case 1n:
      Wr.Got{O.Stop{}, s}
    case 2n+p:
      Wr.Bad{}

def on_read_mode(r: Wr.Dec<Nat>) -> Wr.Dec<O.Mode>:
  match r:
    case Wr.Got{n, s}:
      on_read_mode.tag(n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read_dedup.tag(cap: Nat, n: Nat, s: String) -> Wr.Dec<O.Policy>:
  match n:
    case 0n:
      Wr.Got{O.Keyed{O.Undeclared{}, cap}, s}
    case 1n:
      Wr.Got{O.Keyed{O.Lasting{}, cap}, s}
    case 2n+p:
      Wr.Bad{}

def on_read_dedup(cap: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<O.Policy>:
  match r:
    case Wr.Got{n, s}:
      on_read_dedup.tag(cap, n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read_policy.cap(r: Wr.Dec<Nat>) -> Wr.Dec<O.Policy>:
  match r:
    case Wr.Got{cap, s}:
      on_read_dedup(cap, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def on_read_policy.tag(n: Nat, s: String) -> Wr.Dec<O.Policy>:
  match n:
    case 0n:
      Wr.Got{O.Never{}, s}
    case 1n:
      Wr.Got{O.Safe{}, s}
    case 2n:
      on_read_policy.cap(Wr.get_nat(s))
    case 3n+p:
      Wr.Bad{}

def on_read_policy(r: Wr.Dec<Nat>) -> Wr.Dec<O.Policy>:
  match r:
    case Wr.Got{n, s}:
      on_read_policy.tag(n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read_seen.tag(n: Nat, s: String) -> Wr.Dec<O.Seen>:
  match n:
    case 0n:
      Wr.Got{O.Dark{}, s}
    case 1n:
      Wr.Got{O.Landed{}, s}
    case 2n:
      Wr.Got{O.Clean{}, s}
    case 3n+p:
      Wr.Bad{}

def on_read_seen(r: Wr.Dec<Nat>) -> Wr.Dec<O.Seen>:
  match r:
    case Wr.Got{n, s}:
      on_read_seen.tag(n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.note(r: Wr.Dec<O.Rec>) -> Wr.Dec<FO.Ev>:
  match r:
    case Wr.Got{x, s}:
      Wr.Got{FO.Note{x}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.seen(m: O.Mode, p: O.Policy, r: Wr.Dec<O.Seen>) -> Wr.Dec<FO.Ev>:
  match r:
    case Wr.Got{x, s}:
      Wr.Got{FO.Ask{m, p, x}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.policy(m: O.Mode, r: Wr.Dec<O.Policy>) -> Wr.Dec<FO.Ev>:
  match r:
    case Wr.Got{p, s}:
      on_read.seen(m, p, on_read_seen(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.mode(r: Wr.Dec<O.Mode>) -> Wr.Dec<FO.Ev>:
  match r:
    case Wr.Got{m, s}:
      on_read.policy(m, on_read_policy(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.tag(n: Nat, s: String) -> Wr.Dec<FO.Ev>:
  match n:
    case 0n:
      on_read.note(on_read_rec(Wr.get_nat(s)))
    case 1n:
      on_read.mode(on_read_mode(Wr.get_nat(s)))
    case 2n+p:
      Wr.Bad{}

def on_read.go(r: Wr.Dec<Nat>) -> Wr.Dec<FO.Ev>:
  match r:
    case Wr.Got{n, s}:
      on_read.tag(n, s)
    case Wr.Bad{}:
      Wr.Bad{}

def on_read.end(whole: Bool, e: FO.Ev) -> Maybe<&2, FO.Ev>:
  match whole:
    case True{}:
      Some{e}
    case False{}:
      None{}

def on_read.whole(d: Wr.Dec<FO.Ev>) -> Maybe<&2, FO.Ev>:
  match d:
    case Wr.Got{e, s}:
      on_read.end(Wr.end(s), e)
    case Wr.Bad{}:
      None{}

def on_read(s: String) -> Maybe<&2, FO.Ev>:
  on_read.whole(on_read.go(Wr.get_nat(s)))

type OnKey is Data:
  OnKey{scope: String, id: String}

def on_read_key.end(whole: Bool, a: String, b: String) -> Maybe<&2, OnKey>:
  match whole:
    case True{}:
      Some{OnKey{a, b}}
    case False{}:
      None{}

def on_read_key.id(a: String, d: Wr.Dec<String>) -> Maybe<&2, OnKey>:
  match d:
    case Wr.Got{b, s}:
      on_read_key.end(Wr.end(s), a, b)
    case Wr.Bad{}:
      None{}

def on_read_key.scope(d: Wr.Dec<String>) -> Maybe<&2, OnKey>:
  match d:
    case Wr.Got{a, s}:
      on_read_key.id(a, Wr.get_str(s))
    case Wr.Bad{}:
      None{}

def on_read_key(s: String) -> Maybe<&2, OnKey>:
  on_read_key.scope(Wr.get_str(s))

law once_life_is_spec:
  for +j: List<&2, O.Rec>
  {O.life(j) == S.life_spec(j) : O.Life}

law once_recover_absent_skips:
  for s: O.Seen
  for m: O.Mode
  for p: O.Policy
  {O.recover(O.Absent{}, s, m, p) == O.Skip{} : O.Verdict}

law once_recover_pending_unrun:
  for s: O.Seen
  for p: O.Policy
  {O.recover(O.Pending{}, s, O.Resume{}, p) == O.Launch{} : O.Verdict} &
  {O.recover(O.Pending{}, s, O.Stop{}, p) == O.Abandon{} : O.Verdict}

law once_recover_evidence_first:
  for again: Nat
  for m: O.Mode
  for p: O.Policy
  for s: O.Seen
  for q: O.Policy
  {O.recover(O.Running{again}, O.Landed{}, m, p) == O.Adopt{} : O.Verdict} &
  {O.recover(O.Running{again}, O.Clean{}, m, p) == O.recover(O.Pending{}, s, m, q) : O.Verdict}

law once_recover_dark_stop_unknown:
  for again: Nat
  for p: O.Policy
  {O.recover(O.Running{again}, O.Dark{}, O.Stop{}, p) == O.Interrupt{} : O.Verdict}

law once_recover_dark_repeats_safe:
  for again: Nat
  for p: O.Policy
  for safe: {S.repeat_safe(p, again) == True{} : Bool}
  {O.recover(O.Running{again}, O.Dark{}, O.Resume{}, p) == O.Launch{} : O.Verdict}

law once_recover_dark_unsafe_unknown:
  for again: Nat
  for p: O.Policy
  for unsafe: {S.repeat_safe(p, again) == False{} : Bool}
  {O.recover(O.Running{again}, O.Dark{}, O.Resume{}, p) == O.Interrupt{} : O.Verdict}

law once_recover_ended_settled:
  for l: O.Life
  for s: O.Seen
  for m: O.Mode
  for p: O.Policy
  for ended: {S.settled(l) == True{} : Bool}
  {O.recover(l, s, m, p) == O.Settled{} : O.Verdict}

law once_ended_stays:
  for +j: List<&2, O.Rec>
  for +rest: List<&2, O.Rec>
  for ended: {S.settled(O.life(j)) == True{} : Bool}
  {O.life(List.append(&2, O.Rec, j, rest)) == O.life(j) : O.Life}

def on_replay(j: List<&2, O.Rec>, st: FO.St) -> FO.St:
  match j:
    case Nil{}:
      st
    case r <> rest:
      on_replay(rest, on_state(FO.step(st, on_spell(FO.Note{r}))))

def on_feed(xs: List<&2, String>, st: FO.St) -> FO.St:
  match xs:
    case Nil{}:
      st
    case i <> rest:
      on_feed(rest, on_state(FO.step(st, i)))

def on_next(+j: List<&2, O.Rec>, ev: Maybe<&2, FO.Ev>) -> FO.St & String:
  match ev:
    case None{}:
      (FO.Eff{S.life_spec(j)}, SCon{'E', SCon{' ', "once: malformed event"}})
    case Some{FO.Note{r}}:
      +l = S.life_spec(List.append(&2, O.Rec, j, [r]))
      (FO.Eff{l}, on_spell_life(l))
    case Some{FO.Ask{m, p, s}}:
      (FO.Eff{S.life_spec(j)}, on_spell_verdict(S.verdict_spec(S.life_spec(j), s, m, p)))

def on_closed_reply(e: S.End, ev: Maybe<&2, FO.Ev>) -> String:
  match ev:
    case None{}:
      SCon{'E', SCon{' ', "once: malformed event"}}
    case Some{FO.Note{r}}:
      on_spell_life(S.life_spec.ended(e))
    case Some{FO.Ask{m, p, s}}:
      on_spell_verdict(O.Settled{})

law once_recovery_safety:
  for +j: List<&2, O.Rec>
  for +rest: List<&2, O.Rec>
  for +e: S.End
  for s: O.Seen
  for m: O.Mode
  for p: O.Policy
  for xs: List<&2, String>
  for +i: String
  {FO.step(on_replay(j, on_opened()), i) == on_next(j, on_read(i)) : FO.St & String} &
  ({S.first_end(j) == Some{e} : Maybe<&2, S.End>} ->
    ({O.life(List.append(&2, O.Rec, j, rest)) == S.life_spec.ended(e) : O.Life} &
     {O.recover(O.life(List.append(&2, O.Rec, j, rest)), s, m, p) == O.Settled{} : O.Verdict} &
     {FO.step(on_feed(xs, on_replay(List.append(&2, O.Rec, j, rest), on_opened())), i) == (FO.Eff{S.life_spec.ended(e)}, on_closed_reply(e, on_read(i))) : FO.St & String}))

law once_life_step_is_spec:
  for +j: List<&2, O.Rec>
  for r: O.Rec
  {O.life.step(S.life_spec(j), r) == S.life_spec(List.append(&2, O.Rec, j, [r])) : O.Life}

law once_step_is_spec:
  for +es: List<&2, FO.Ev>
  for fits: {on_fit(es) == True{} : Bool}
  {on_replies(es, on_opened()) == on_spec(es, Nil{}) : List<&2, String>}

law once_never_takes_hold_twice:
  for +es: List<&2, S.Ev>
  {Nat.is_le(S.lands(wd_run(es, S.w0(), O.Never{})), 1n) == True{} : Bool}

law once_never_launches_twice:
  for +es: List<&2, S.Ev>
  {Nat.is_le(S.launches(wd_run(S.dim(es), S.w0(), O.Never{})), 1n) == True{} : Bool}

law once_keyed_sends_capped:
  for +d: O.Dedup
  for +cap: Nat
  for +es: List<&2, S.Ev>
  {Nat.is_le(S.launches(wd_run(S.dim(es), S.w0(), O.Keyed{d, cap})), 1n+cap) == True{} : Bool}

law once_undeduped_sends_once:
  for +d: O.Dedup
  for +no: {S.lasting(d) == False{} : Bool}
  for +cap: Nat
  for +es: List<&2, S.Ev>
  {Nat.is_le(S.launches(wd_run(S.dim(es), S.w0(), O.Keyed{d, cap})), 1n) == True{} : Bool}

law once_done_ran:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  {Bool.or(Bool.not(S.is_ran(S.life(wd_run(es, S.w0(), p)))), Nat.is_le(1n, S.lands(wd_run(es, S.w0(), p)))) == True{} : Bool}

law once_unstarted_never_ran:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  {Bool.or(Bool.not(S.is_void(S.life(wd_run(es, S.w0(), p)))), Nat.is_eq(S.lands(wd_run(es, S.w0(), p)), 0n)) == True{} : Bool}

law once_ends_once:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  {Nat.is_le(S.ends(wd_run(es, S.w0(), p)), 1n) == True{} : Bool}

law once_ended_never_launches:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  {S.late(wd_run(es, S.w0(), p)) == 0n : Nat}

law once_unrun_resumes:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  for look: Bool
  {Bool.or(Bool.not(wd_waits(wd_run(es, S.w0(), p))), wd_live(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Resume{}, look}, p))) == True{} : Bool}

law once_unknown_is_said:
  for +es: List<&2, S.Ev>
  for m: O.Mode
  {Bool.or(Bool.not(wd_cut(wd_run(es, S.w0(), O.Never{}))), Bool.and(wd_lost(wd_step(wd_run(es, S.w0(), O.Never{}), S.Tick{m, False{}}, O.Never{})), Bool.not(wd_live(wd_step(wd_run(es, S.w0(), O.Never{}), S.Tick{m, False{}}, O.Never{}))))) == True{} : Bool}

law once_stop_settles:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  for look: Bool
  {Bool.or(wd_live(wd_run(es, S.w0(), p)), Bool.and(wd_closed(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Stop{}, look}, p)), Bool.and(Bool.not(wd_live(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Stop{}, look}, p))), Nat.is_eq(S.launches(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Stop{}, look}, p)), S.launches(wd_run(es, S.w0(), p)))))) == True{} : Bool}

law once_unknown_moves_on:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  for look: Bool
  {Bool.or(wd_live(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Resume{}, look}, p)), wd_closed(wd_step(wd_run(es, S.w0(), p), S.Tick{O.Resume{}, look}, p))) == True{} : Bool}

law once_unknown_told_once:
  for +p: O.Policy
  for +es: List<&2, S.Ev>
  {wd_told(es, S.w0(), p) == S.told_spec(S.life(wd_run(es, S.w0(), p))) : Nat}

law once_tool_gate_agrees:
  for stored: Tc.Replay
  for now: Tc.Replay
  for s: O.Seen
  for p: O.Policy
  for again: Nat
  {on_go(True{}, O.recover(O.Running{again}, O.Dark{}, O.Resume{}, on_both(stored, now))) == Tc.gate(Tc.Recover{True{}, stored, Tc.Offered{now}}) : Tc.Go} &
  {on_go(True{}, O.recover(O.Running{again}, O.Dark{}, O.Resume{}, O.Never{})) == Tc.gate(Tc.Recover{True{}, stored, Tc.Gone{}}) : Tc.Go} &
  {on_go(True{}, O.recover(O.Running{again}, O.Dark{}, O.Stop{}, p)) == Tc.gate(Tc.Stop{True{}, True{}, True{}}) : Tc.Go} &
  {on_go(False{}, O.recover(O.Pending{}, s, O.Stop{}, p)) == Tc.gate(Tc.Stop{True{}, True{}, False{}}) : Tc.Go} &
  {on_go(False{}, O.recover(O.Pending{}, s, O.Resume{}, p)) == Tc.gate(Tc.Enter{True{}, Tc.Offered{now}}) : Tc.Go}

law once_key_distinct:
  for +a: String
  for +b: String
  for +c: String
  for +d: String
  for fa: {LawsBase.wire_fits(String.length(a)) == True{} : Bool}
  for fb: {LawsBase.wire_fits(String.length(b)) == True{} : Bool}
  for fc: {LawsBase.wire_fits(String.length(c)) == True{} : Bool}
  for fd: {LawsBase.wire_fits(String.length(d)) == True{} : Bool}
  for same: {FO.ffi(on_spell_key(a, b)) == FO.ffi(on_spell_key(c, d)) : String}
  {a == c : String} & {b == d : String}

law once_key_never_err:
  for +a: String
  for +b: String
  for fa: {LawsBase.wire_fits(String.length(a)) == True{} : Bool}
  for fb: {LawsBase.wire_fits(String.length(b)) == True{} : Bool}
  {LawsBase.wire_opens_err(FO.ffi(on_spell_key(a, b))) == False{} : Bool}

law once_key_reads_back:
  for +a: String
  for +b: String
  for +fa: {LawsBase.wire_fits(String.length(a)) == True{} : Bool}
  for +fb: {LawsBase.wire_fits(String.length(b)) == True{} : Bool}
  {on_read_key(FO.ffi(on_spell_key(a, b))) == Some{OnKey{a, b}} : Maybe<&2, OnKey>}

law once_key_malformed_exact:
  for +i: String
  for no: {on_read_key(i) == None{} : Maybe<&2, OnKey>}
  {FO.ffi(i) == SCon{'E', SCon{' ', "once: malformed key"}} : String}

law once_entry_reads:
  for +j: List<&2, O.Rec>
  for +r: O.Rec
  for m: O.Mode
  for +p: O.Policy
  for s: O.Seen
  for fit: {on_fit.policy(p) == True{} : Bool}
  {FO.step(FO.Eff{S.life_spec(j)}, on_spell(FO.Note{r})) == (FO.Eff{S.life_spec(List.append(&2, O.Rec, j, [r]))}, on_spell_life(S.life_spec(List.append(&2, O.Rec, j, [r])))) : FO.St & String} &
  {FO.step(FO.Eff{S.life_spec(j)}, on_spell(FO.Ask{m, p, s})) == (FO.Eff{S.life_spec(j)}, on_spell_verdict(S.verdict_spec(S.life_spec(j), s, m, p))) : FO.St & String}

law once_entry_malformed_exact:
  for +l: O.Life
  for +i: String
  for no: {on_read(i) == None{} : Maybe<&2, FO.Ev>}
  {FO.step(FO.Eff{l}, i) == (FO.Eff{l}, SCon{'E', SCon{' ', "once: malformed event"}}) : FO.St & String}

law once_entry_open_exact:
  for +c: Char
  for +i: String
  {FO.open("") == (FO.Eff{O.Absent{}}, "0,") : FO.St & String} &
  {FO.open(SCon{c, i}) == (FO.Refused{}, SCon{'E', SCon{' ', "once: malformed open"}}) : FO.St & String}

law once_entry_shut:
  for +i: String
  {FO.step(FO.Refused{}, i) == (FO.Refused{}, SCon{'E', SCon{' ', "once: the open was refused"}}) : FO.St & String}

law once_entry_example:
  {on_replies([FO.Note{O.Intended{}}, FO.Note{O.Started{}}, FO.Ask{O.Resume{}, O.Never{}, O.Dark{}}, FO.Ask{O.Resume{}, O.Safe{}, O.Dark{}}, FO.Ask{O.Stop{}, O.Safe{}, O.Dark{}}, FO.Ask{O.Resume{}, O.Never{}, O.Landed{}}, FO.Ask{O.Resume{}, O.Never{}, O.Clean{}}, FO.Note{O.Started{}}, FO.Ask{O.Resume{}, O.Keyed{O.Lasting{}, 1n}, O.Dark{}}, FO.Ask{O.Resume{}, O.Keyed{O.Lasting{}, 2n}, O.Dark{}}, FO.Ask{O.Resume{}, O.Keyed{O.Undeclared{}, 2n}, O.Dark{}}, FO.Note{O.Unknown{}}, FO.Note{O.Finished{}}, FO.Ask{O.Resume{}, O.Safe{}, O.Landed{}}], on_opened()) == ["1,", "2,0,", "3,", "1,", "3,", "2,", "1,", "2,1,", "3,", "1,", "3,", "4,", "4,", "5,"] : List<&2, String>} &
  {on_replies([FO.Note{O.Intended{}}, FO.Ask{O.Resume{}, O.Never{}, O.Dark{}}, FO.Ask{O.Stop{}, O.Never{}, O.Dark{}}], on_opened()) == ["1,", "1,", "4,"] : List<&2, String>} &
  {[on_reply(FO.step(on_opened(), "0,1,")), on_reply(FO.step(on_opened(), "1,0,2,3,1,0,")), on_reply(FO.step(on_opened(), "1,0,2,3,2,0,")), on_reply(FO.step(on_opened(), "2,")), on_reply(FO.step(on_opened(), "1,0,")), on_reply(FO.step(on_opened(), "0,1,x")), on_reply(FO.step(on_opened(), "0,5,"))] == ["2,0,", "0,", SCon{'E', SCon{' ', "once: malformed event"}}, SCon{'E', SCon{' ', "once: malformed event"}}, SCon{'E', SCon{' ', "once: malformed event"}}, SCon{'E', SCon{' ', "once: malformed event"}}, SCon{'E', SCon{' ', "once: malformed event"}}] : List<&2, String>} &
  {[FO.ffi("2,s13,t:9"), FO.ffi("2,s13,t:9x"), FO.ffi("2,s1")] == ["2,s13,t:9", SCon{'E', SCon{' ', "once: malformed key"}}, SCon{'E', SCon{' ', "once: malformed key"}}] : List<&2, String>}
