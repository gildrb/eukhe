import Base
import ../../bend/run/state.bend as RnState
import ../../bend/run/recovery.bend as RnRecovery
import ../../bend/run/decision.bend as RnDecision
import ../../bend/ffi_run.bend as FRn
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def empty_note(k: RnRecovery.Rk) -> Bool:
  match k:
    case RnRecovery.Free{}:
      False{}
    case RnRecovery.Longs{}:
      False{}
    case RnRecovery.Leaks{}:
      False{}
    case RnRecovery.Loops{}:
      False{}
    case RnRecovery.Empties{}:
      True{}

def length_note(k: RnRecovery.Rk) -> Bool:
  match k:
    case RnRecovery.Free{}:
      False{}
    case RnRecovery.Longs{}:
      True{}
    case RnRecovery.Leaks{}:
      False{}
    case RnRecovery.Loops{}:
      False{}
    case RnRecovery.Empties{}:
      False{}

def climb(fuel: Nat, +rc: RnRecovery.RCfg, +s: RnDecision.Stuck, +h: RnDecision.Help) -> List<&2, RnDecision.Help>:
  match fuel:
    case 0n:
      [h]
    case 1n+f:
      match h:
        case RnDecision.Runs{}:
          [RnDecision.Runs{}]
        case RnDecision.Redoes{+n}:
          RnDecision.Redoes{n} <> climb(f, rc, s, RnDecision.decide.recover(rc, s, RnRecovery.Longs{}, n))
        case RnDecision.Quits{}:
          [RnDecision.Quits{}]
        case RnDecision.Compacts{}:
          [RnDecision.Compacts{}]
        case RnDecision.Lowers{+n}:
          RnDecision.Lowers{n} <> climb(f, rc, s, RnDecision.decide.recover(rc, s, RnRecovery.Longs{}, n))

def ups(m: Nat, +j: Nat, tail: List<&2, RnDecision.Help>) -> List<&2, RnDecision.Help>:
  match m:
    case 0n:
      tail
    case 1n+q:
      RnDecision.Redoes{1n+j} <> ups(q, 1n+j, tail)

def ladder_end(lower: Bool, n: Nat) -> List<&2, RnDecision.Help>:
  match lower:
    case True{}:
      [RnDecision.Lowers{1n+n}, RnDecision.Quits{}]
    case False{}:
      [RnDecision.Quits{}]

def think_ask(long: Nat, leak: Nat, redirect: Nat, repeat: Nat, w: Nat, c: Nat, p: Nat, o: Nat, row: Nat) -> String:
  Wr.put_nat(5n, Wr.put_nat(long, Wr.put_nat(leak, Wr.put_nat(redirect, Wr.put_nat(repeat, Wr.put_nat(0n, Wr.put_nat(w, Wr.put_nat(c, Wr.put_nat(p, Wr.put_nat(o, Wr.put_bool(False{}, Wr.put_bool(False{}, Wr.put_nat(1n, Wr.put_nat(row, ""))))))))))))))

def think_fits(long: Nat, leak: Nat, redirect: Nat, repeat: Nat, w: Nat, c: Nat, p: Nat, o: Nat, row: Nat) -> Bool:
  Bool.and(Bool.and(LawsBase.wire_fits(long), Bool.and(LawsBase.wire_fits(leak), Bool.and(LawsBase.wire_fits(redirect), LawsBase.wire_fits(repeat)))), Bool.and(Bool.and(Bool.and(LawsBase.wire_fits(w), LawsBase.wire_fits(c)), Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(o))), LawsBase.wire_fits(row)))

def is_calls(q: RnState.Reply) -> Bool:
  match q:
    case RnState.Plain{}:
      False{}
    case RnState.Calls{}:
      True{}
    case RnState.Deferred{}:
      False{}
    case RnState.Error{retryable, noted}:
      False{}
    case RnState.Overflow{cut}:
      False{}

def is_plain(q: RnState.Reply) -> Bool:
  match q:
    case RnState.Plain{}:
      True{}
    case RnState.Calls{}:
      False{}
    case RnState.Deferred{}:
      False{}
    case RnState.Error{retryable, noted}:
      False{}
    case RnState.Overflow{cut}:
      False{}

def is_answer(t: RnDecision.Then) -> Bool:
  match t:
    case RnDecision.DoAnswer{}:
      True{}
    case RnDecision.DoTools{}:
      False{}
    case RnDecision.DoPoll{}:
      False{}
    case RnDecision.DoRetry{}:
      False{}
    case RnDecision.DoNote{}:
      False{}
    case RnDecision.DoCompact{}:
      False{}
    case RnDecision.DoFail{}:
      False{}
    case RnDecision.DoLate{}:
      False{}

def kept_rounds(n: Nat, +h: Nat) -> List<&2, RnRecovery.Out>:
  match n:
    case 0n:
      []
    case 1n+m:
      RnRecovery.Ran{h, True{}} <> kept_rounds(m, h)

law stop_empty_three_notes_then_fails:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for other: {empty_note(k) == False{} : Bool}
  {[RnDecision.decide.recover(rc, RnDecision.Emptied{}, k, row), RnDecision.decide.recover(rc, RnDecision.Emptied{}, RnRecovery.Empties{}, 1n), RnDecision.decide.recover(rc, RnDecision.Emptied{}, RnRecovery.Empties{}, 2n), RnDecision.decide.recover(rc, RnDecision.Emptied{}, RnRecovery.Empties{}, 3n)] == [RnDecision.Redoes{1n}, RnDecision.Redoes{2n}, RnDecision.Redoes{3n}, RnDecision.Quits{}] : List<&2, RnDecision.Help>}

law stop_empty_capped_at_three:
  for +rc: RnRecovery.RCfg
  for +x: Nat
  {RnDecision.decide.recover(rc, RnDecision.Emptied{}, RnRecovery.Empties{}, 3n+x) == RnDecision.Quits{} : RnDecision.Help}

def empty_helps(n: Nat, +rc: RnRecovery.RCfg, r: RnRecovery.Rec) -> List<&2, RnDecision.Help>:
  match n:
    case 0n:
      []
    case 1n+m:
      +d = RnRecovery.Rec.step(rc, RnRecovery.Empty{}, r)
      RnDecision.Help.of(d) <> empty_helps(m, rc, RnRecovery.Dec.r(d))

law stop_empty_ladder_ends:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +x: Nat
  for other: {empty_note(k) == False{} : Bool}
  {empty_helps(4n, rc, RnRecovery.Rec{k, row, same, last}) == [RnDecision.Redoes{1n}, RnDecision.Redoes{2n}, RnDecision.Redoes{3n}, RnDecision.Quits{}] : List<&2, RnDecision.Help>} &
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{RnRecovery.Empties{}, 3n+x, same, last})) == RnRecovery.Quit{} : RnRecovery.Act}

law stop_empty_row_starts_at_one:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for other: {empty_note(k) == False{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Empties{}, 1n, same, last}} : RnRecovery.Dec}

law stop_think_entry_follows_the_cap:
  for +k: Nat
  for +x: Nat
  for +le: Nat
  for +re: Nat
  for +rp: Nat
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for fa: {think_fits(1n+Nat.add(x, k), le, re, rp, w, c, p, o, k) == True{} : Bool}
  for fb: {think_fits(k, le, re, rp, w, c, p, o, k) == True{} : Bool}
  {[FRn.ffi(think_ask(1n+Nat.add(x, k), le, re, rp, w, c, p, o, k)), FRn.ffi(think_ask(k, le, re, rp, w, c, p, o, k))] == [Wr.put_nat(1n, Wr.put_nat(1n+k, "")), Wr.put_nat(2n, "")] : List<&2, String>}

law stop_think_ladder_climbs:
  for +rc: RnRecovery.RCfg
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for other: {length_note(k) == False{} : Bool}
  {climb(1n+RnRecovery.RCfg.long(rc), rc, RnDecision.Thought{w, c, p, o, False{}, lower}, RnDecision.decide.recover(rc, RnDecision.Thought{w, c, p, o, False{}, lower}, k, row)) == ups(RnRecovery.RCfg.long(rc), 0n, ladder_end(lower, RnRecovery.RCfg.long(rc))) : List<&2, RnDecision.Help>}

law stop_think_capped_past_the_ladder:
  for +rc: RnRecovery.RCfg
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for +lower: Bool
  for +x: Nat
  {RnDecision.decide.recover(rc, RnDecision.Thought{w, c, p, o, False{}, lower}, RnRecovery.Longs{}, 1n+Nat.add(RnRecovery.RCfg.long(rc), x)) == RnDecision.Quits{} : RnDecision.Help}

law stop_think_row_starts_at_one:
  for +lg: Nat
  for +lk: Nat
  for +rd: Nat
  for +rp: Nat
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for other: {length_note(k) == False{} : Bool}
  {RnRecovery.Rec.step(RnRecovery.RCfg{1n+lg, lk, rd, rp}, RnRecovery.Think{False{}, lower}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Longs{}, 1n, same, last}} : RnRecovery.Dec}

law stop_think_compacts_when_window_ran_out:
  for +rc: RnRecovery.RCfg
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for below: {Nat.is_lt(o, c) == True{} : Bool}
  for reach: {Nat.is_le(1n+w, Nat.add(Nat.add(p, o), 8192n)) == True{} : Bool}
  {RnDecision.decide.recover(rc, RnDecision.Thought{1n+w, c, p, o, True{}, lower}, k, row) == RnDecision.Compacts{} : RnDecision.Help}

law stop_think_unknown_window_or_catalog_cut:
  for +rc: RnRecovery.RCfg
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for +x: Nat
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  {RnDecision.decide.recover(rc, RnDecision.Thought{0n, c, p, o, True{}, lower}, k, row) == RnDecision.Compacts{} : RnDecision.Help} &
  {RnDecision.decide.recover(rc, RnDecision.Thought{1n+w, c, p, Nat.add(c, x), True{}, lower}, k, row) == RnDecision.decide.recover(rc, RnDecision.Thought{1n+w, c, p, Nat.add(c, x), False{}, lower}, k, row) : RnDecision.Help}

law stop_think_room_left_never_compacts:
  for +rc: RnRecovery.RCfg
  for +w: Nat
  for +c: Nat
  for +p: Nat
  for +o: Nat
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for room: {Nat.is_lt(Nat.add(Nat.add(p, o), 8192n), w) == True{} : Bool}
  {RnDecision.decide.recover(rc, RnDecision.Thought{w, c, p, o, True{}, lower}, k, row) == RnDecision.decide.recover(rc, RnDecision.Thought{w, c, p, o, False{}, lower}, k, row) : RnDecision.Help}

law stop_shrink_once_a_generation:
  for +l: RnDecision.Lim
  for +at: Nat
  for +notes: Nat
  for +waited: Nat
  for +k: Nat
  for -pass: RnState.Reply
  {RnDecision.decide.reply(l, RnDecision.At{at, notes, k, waited, False{}}, RnRecovery.Act.reply(RnRecovery.Shrink{}, pass), False{}) == RnDecision.DoCompact{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, RnDecision.At{at, notes, k, waited, True{}}, RnRecovery.Act.reply(RnRecovery.Shrink{}, pass), False{}) == RnDecision.DoFail{} : RnDecision.Then}

law stop_act_runs_only_calls:
  for a: RnRecovery.Act
  {RnRecovery.Act.runs(a) == is_calls(RnRecovery.Act.reply(a, RnState.Plain{})) : Bool}

law stop_act_only_pass_keeps:
  for a: RnRecovery.Act
  for +q: RnState.Reply
  {RnRecovery.Act.helps(a) == Bool.not(is_plain(RnRecovery.Act.reply(a, RnState.Plain{}))) : Bool} &
  {RnRecovery.Act.reply(RnRecovery.Pass{}, q) == q : RnState.Reply}

law stop_act_never_answers:
  for a: RnRecovery.Act
  for +q: RnState.Reply
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for helps: {RnRecovery.Act.helps(a) == True{} : Bool}
  {is_answer(RnDecision.decide.reply(l, t, RnRecovery.Act.reply(a, q), False{})) == False{} : Bool}

law stop_capped_past_the_cap:
  for +rc: RnRecovery.RCfg
  for +x: Nat
  {RnRecovery.Rk.capped(rc, RnRecovery.Longs{}, Nat.add(2n+RnRecovery.RCfg.long(rc), x)) == False{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Leaks{}, Nat.add(1n+RnRecovery.RCfg.leak(rc), x)) == False{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Loops{}, Nat.add(1n+RnRecovery.RCfg.redirect(rc), x)) == False{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Empties{}, 4n+x) == False{} : Bool}

law stop_repeat_row_counts:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +n: Nat
  for fresh: {Nat.is_lt(n, RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  {RnRecovery.Rec.same(RnRecovery.Rec.run(rc, kept_rounds(n, h))) == n : Nat}

law stop_repeat_row_restarts:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +h2: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for two: {Nat.is_lt(1n, RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  for other: {Nat.is_eq(h, h2) == False{} : Bool}
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Ran{h2, kept}, RnRecovery.Rec{k, row, same, h})) == RnRecovery.Exec{} : RnRecovery.Act} &
  {RnRecovery.Rec.same(RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Ran{h2, kept}, RnRecovery.Rec{k, row, same, h}))) == 1n : Nat}

law stop_repeat_progress_restarts:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for fresh: {RnRecovery.below(RnRecovery.again(same, last, h), RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Ran{h, False{}}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Exec{}, RnRecovery.Rec{RnRecovery.Free{}, 0n, 1n, h}} : RnRecovery.Dec}
