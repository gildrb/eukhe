import Base
import ../bend/cron.bend as Cr
import ../bend/cron_store.bend as CS
import ../bend/cron_beats.bend as CB
import ./cron.bend as Cron
import ./cron_store.bend as CronStore

def flag_spec(r: CB.Row) -> Bool:
  match r:
    case CB.Row{s, fl, hb, f}:
      hb

def flags_spec(rs: List<&2, CB.Row>) -> List<&2, Bool>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      flag_spec(r) <> flags_spec(t)

def flags_after_spec(a: CB.Act, fs: List<&2, Bool>) -> List<&2, Bool>:
  match a:
    case CB.AHeartbeat{s, file, p, at}:
      True{} <> fs
    case CB.AJob{s, file, p, at}:
      False{} <> fs
    case CB.AOn{i, op}:
      fs
    case CB.ARebind{s, file, keep}:
      fs
    case CB.ALose{}:
      Nil{}

def keep_spec(b: Bool, r: CB.Row, rest: List<&2, CB.Row>) -> List<&2, CB.Row>:
  match b:
    case True{}:
      r <> rest
    case False{}:
      rest

def beats_spec(+s: Nat, rs: List<&2, CB.Row>) -> List<&2, CB.Row>:
  match rs:
    case Nil{}:
      Nil{}
    case +r <> t:
      keep_spec(Cron.beat_spec(s, r), r, beats_spec(s, t))

law cron_heartbeat_flags:
  for +a: CB.Act
  for +rs: List<&2, CB.Row>
  {flags_spec(CB.step(a, rs)) == flags_after_spec(a, flags_spec(rs)) : List<&2, Bool>}

law cron_heartbeat_replaces:
  for +s: Nat
  for +file: Nat
  for +p: CS.Plan
  for +at: Nat
  for +rs: List<&2, CB.Row>
  {beats_spec(s, CB.step(CB.AHeartbeat{s, file, p, at}, rs)) == [CB.Row{s, file, True{}, CS.Fact{Cr.Active{}, p, Some{at}, 0n}}] : List<&2, CB.Row>}

law cron_heartbeat_replaces_example:
  {CB.run([CB.AHeartbeat{0n, 0n, CS.PEvery{60000n}, 0n}, CB.AHeartbeat{0n, 0n, CS.PEvery{60000n}, 5n}]) == [CB.Row{0n, 0n, True{}, CS.Fact{Cr.Active{}, CS.PEvery{60000n}, Some{5n}, 0n}}, CB.Row{0n, 0n, True{}, CS.Fact{Cr.Cancelled{}, CS.PEvery{60000n}, None{}, 0n}}] : List<&2, CB.Row>}

type Sets is Data:
  SKeep{}
  SNext{nx: Maybe<&2, Nat>}
  SStNext{st: Cr.Status, nx: Maybe<&2, Nat>}
  SAll{st: Cr.Status, nx: Maybe<&2, Nat>, k: Nat}

def next_run_spec(n: CS.Next, r: Nat) -> Maybe<&2, Nat>:
  match n:
    case CS.NNone{}:
      None{}
    case CS.NAt{ms}:
      Some{ms}
    case CS.NRoll{}:
      Some{r}

def took_sets_spec(t: CS.Took, r: Nat) -> Sets:
  match t:
    case CS.Keep{}:
      SKeep{}
    case CS.Roll{n}:
      SNext{next_run_spec(n, r)}
    case CS.Claimed{n}:
      SNext{next_run_spec(n, r)}

def back_sets_spec(b: CS.Back, at: Nat) -> Sets:
  match b:
    case CS.Kept{}:
      SKeep{}
    case CS.Interrupted{st, nx}:
      SStNext{st, nx}
    case CS.Refire{}:
      SStNext{Cr.Active{}, Some{at}}

def fin_sets_spec(x: CS.Fin, r: Nat) -> Sets:
  match x:
    case CS.Untouched{}:
      SKeep{}
    case CS.Ran{st, n, k}:
      SAll{st, next_run_spec(n, r), k}
    case CS.Skipped{st, n, k}:
      SAll{st, next_run_spec(n, r), k}

def cut_sets_spec(x: CS.Cut) -> Sets:
  match x:
    case CS.Same{}:
      SKeep{}
    case CS.Cut{st, nx}:
      SStNext{st, nx}

def again_sets_spec(x: CS.Again, r: Nat) -> Sets:
  match x:
    case CS.Resumed{st, n, k}:
      SAll{st, next_run_spec(n, r), k}
    case CS.Ended{}:
      SKeep{}
    case CS.NotRecurring{}:
      SKeep{}

def edit_sets_spec(x: CS.Edit) -> Sets:
  match x:
    case CS.Locked{}:
      SKeep{}
    case CS.Edited{st, nx}:
      SStNext{st, nx}

def sets_spec(op: CB.Op, +f: CS.Fact) -> Sets:
  match op:
    case CB.OTake{c, d, n, r}:
      took_sets_spec(CronStore.take_spec(f, c, d, n), r)
    case CB.ORecover{c, at}:
      back_sets_spec(CronStore.recover_spec(f, c), at)
    case CB.OFinish{u, a, b, n, r}:
      fin_sets_spec(CronStore.finish_spec(u, f, a, b, n), r)
    case CB.OCancel{}:
      cut_sets_spec(CronStore.cancel_spec(f))
    case CB.OResume{n, r}:
      again_sets_spec(CronStore.resume_spec(f, n), r)
    case CB.OHalt{how}:
      cut_sets_spec(CronStore.halt_spec(f, how))
    case CB.OEdit{at}:
      edit_sets_spec(CronStore.edit_spec(f, at))

def written_spec(w: Sets, f: CS.Fact) -> CS.Fact:
  match w:
    case SKeep{}:
      f
    case SNext{nx2}:
      match f:
        case CS.Fact{st, p, nx, k}:
          CS.Fact{st, p, nx2, k}
    case SStNext{st2, nx2}:
      match f:
        case CS.Fact{st, p, nx, k}:
          CS.Fact{st2, p, nx2, k}
    case SAll{st2, nx2, k2}:
      match f:
        case CS.Fact{st, p, nx, k}:
          CS.Fact{st2, p, nx2, k2}

def decided_spec(+op: CB.Op, r: CB.Row) -> CB.Row:
  match r:
    case CB.Row{s, fl, hb, +f}:
      CB.Row{s, fl, hb, written_spec(sets_spec(op, f), f)}

def decide_spec(rs: List<&2, CB.Row>, i: Nat, +op: CB.Op) -> List<&2, CB.Row>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match i:
        case 0n:
          decided_spec(op, r) <> t
        case 1n+q:
          r <> decide_spec(t, q, op)

def made_spec(m: CS.Made, p: CS.Plan) -> CS.Fact:
  match m:
    case CS.Made{st, n, k}:
      CS.Fact{st, p, Some{n}, k}

def new_row_spec(s: Nat, file: Nat, hb: Bool, p: CS.Plan, at: Nat) -> CB.Row:
  CB.Row{s, file, hb, made_spec(CronStore.make_spec(at), p)}

def stopped_spec(+f: CS.Fact) -> CS.Fact:
  written_spec(cut_sets_spec(CronStore.halt_spec(f, CS.HStop{})), f)

def stop_when_spec(b: Bool, +f: CS.Fact) -> CS.Fact:
  match b:
    case True{}:
      stopped_spec(f)
    case False{}:
      f

def beat_row_spec(+s: Nat, r: CB.Row) -> CB.Row:
  match r:
    case CB.Row{+s2, fl, +hb, +f}:
      CB.Row{s2, fl, hb, stop_when_spec(Bool.and(hb, Nat.is_eq(s2, s)), f)}

def beat_rows_spec(+s: Nat, rs: List<&2, CB.Row>) -> List<&2, CB.Row>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      beat_row_spec(s, r) <> beat_rows_spec(s, t)

def moved_row_spec(moved: Bool, kept: Bool, +s: Nat, +file: Nat, s2: Nat, fl: Nat, +hb: Bool, +f: CS.Fact) -> CB.Row:
  match moved:
    case True{}:
      CB.Row{s, file, hb, stop_when_spec(Bool.and(hb, Bool.not(kept)), f)}
    case False{}:
      CB.Row{s2, fl, hb, f}

def rebound_row_spec(+s: Nat, +file: Nat, +keep: Nat, +i: Nat, r: CB.Row) -> CB.Row:
  match r:
    case CB.Row{+s2, +fl, hb, f}:
      moved_row_spec(Bool.or(Nat.is_eq(s2, s), Nat.is_eq(fl, file)), Nat.is_eq(i, keep), s, file, s2, fl, hb, f)

def rebound_spec(rs: List<&2, CB.Row>, +s: Nat, +file: Nat, +keep: Nat, +i: Nat) -> List<&2, CB.Row>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      rebound_row_spec(s, file, keep, i, r) <> rebound_spec(t, s, file, keep, 1n+i)

def beats_step_spec(a: CB.Act, rs: List<&2, CB.Row>) -> List<&2, CB.Row>:
  match a:
    case CB.AHeartbeat{+s, file, p, at}:
      new_row_spec(s, file, True{}, p, at) <> beat_rows_spec(s, rs)
    case CB.AJob{s, file, p, at}:
      new_row_spec(s, file, False{}, p, at) <> rs
    case CB.AOn{i, op}:
      decide_spec(rs, i, op)
    case CB.ARebind{s, file, keep}:
      rebound_spec(rs, s, file, keep, 0n)
    case CB.ALose{}:
      Nil{}

law cron_beats_step_exact:
  for +a: CB.Act
  for +rs: List<&2, CB.Row>
  {CB.step(a, rs) == beats_step_spec(a, rs) : List<&2, CB.Row>}

law cron_heartbeat_other_session_example:
  {CB.run([CB.AHeartbeat{0n, 0n, CS.PEvery{60000n}, 0n}, CB.AHeartbeat{1n, 1n, CS.PEvery{60000n}, 5n}]) == [CB.Row{1n, 1n, True{}, CS.Fact{Cr.Active{}, CS.PEvery{60000n}, Some{5n}, 0n}}, CB.Row{0n, 0n, True{}, CS.Fact{Cr.Active{}, CS.PEvery{60000n}, Some{0n}, 0n}}] : List<&2, CB.Row>}
