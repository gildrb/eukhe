import Base
import ../../bend/run/decision.bend as RnDecision
import ../../bend/run/recovery.bend as RnRecovery
import ../../bend/run/state.bend as RnState
import ../../bend/run/step.bend as RnStep
import ./model.bend as RunModel

def leak_note(k: RnRecovery.Rk) -> Bool:
  match k:
    case RnRecovery.Free{}:
      False{}
    case RnRecovery.Longs{}:
      False{}
    case RnRecovery.Leaks{}:
      True{}
    case RnRecovery.Loops{}:
      False{}
    case RnRecovery.Empties{}:
      False{}

def loop_note(k: RnRecovery.Rk) -> Bool:
  match k:
    case RnRecovery.Free{}:
      False{}
    case RnRecovery.Longs{}:
      False{}
    case RnRecovery.Leaks{}:
      False{}
    case RnRecovery.Loops{}:
      True{}
    case RnRecovery.Empties{}:
      False{}

def helps(fuel: Nat, +rc: RnRecovery.RCfg, +s: RnDecision.Stuck, +k: RnRecovery.Rk, +h: RnDecision.Help) -> List<&2, RnDecision.Help>:
  match fuel:
    case 0n:
      [h]
    case 1n+f:
      match h:
        case RnDecision.Runs{}:
          [RnDecision.Runs{}]
        case RnDecision.Redoes{+n}:
          RnDecision.Redoes{n} <> helps(f, rc, s, k, RnDecision.decide.recover(rc, s, k, n))
        case RnDecision.Quits{}:
          [RnDecision.Quits{}]
        case RnDecision.Compacts{}:
          [RnDecision.Compacts{}]
        case RnDecision.Lowers{n}:
          [RnDecision.Lowers{n}]

def notes_then_quit(m: Nat, +j: Nat) -> List<&2, RnDecision.Help>:
  match m:
    case 0n:
      [RnDecision.Quits{}]
    case 1n+q:
      RnDecision.Redoes{1n+j} <> notes_then_quit(q, 1n+j)

law rec_leak_notes_then_fails:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +x: Nat
  for other: {leak_note(k) == False{} : Bool}
  {helps(1n+RnRecovery.RCfg.leak(rc), rc, RnDecision.Leaked{}, RnRecovery.Leaks{}, RnDecision.decide.recover(rc, RnDecision.Leaked{}, k, row)) == notes_then_quit(RnRecovery.RCfg.leak(rc), 0n) : List<&2, RnDecision.Help>} &
  {RnDecision.decide.recover(rc, RnDecision.Leaked{}, RnRecovery.Leaks{}, Nat.add(RnRecovery.RCfg.leak(rc), x)) == RnDecision.Quits{} : RnDecision.Help}

law rec_repeat_runs_below_cap:
  for +rc: RnRecovery.RCfg
  for +before: Nat
  for +k: RnRecovery.Rk
  for +row: Nat
  for fresh: {Nat.is_lt(1n+before, RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  {RnDecision.decide.recover(rc, RnDecision.Repeats{before}, k, row) == RnDecision.Runs{} : RnDecision.Help}

law rec_repeat_redirects_then_fails:
  for +rc: RnRecovery.RCfg
  for +before: Nat
  for +k: RnRecovery.Rk
  for +row: Nat
  for +x: Nat
  for +rep: {Nat.is_le(RnRecovery.RCfg.repeat(rc), 1n+before) == True{} : Bool}
  for other: {loop_note(k) == False{} : Bool}
  {helps(1n+RnRecovery.RCfg.redirect(rc), rc, RnDecision.Repeats{before}, RnRecovery.Loops{}, RnDecision.decide.recover(rc, RnDecision.Repeats{before}, k, row)) == notes_then_quit(RnRecovery.RCfg.redirect(rc), 0n) : List<&2, RnDecision.Help>} &
  {RnDecision.decide.recover(rc, RnDecision.Repeats{before}, RnRecovery.Loops{}, Nat.add(RnRecovery.RCfg.redirect(rc), x)) == RnDecision.Quits{} : RnDecision.Help}

law rec_row_zero_is_no_note:
  for +rc: RnRecovery.RCfg
  for +s: RnDecision.Stuck
  for +k: RnRecovery.Rk
  {RnDecision.decide.recover(rc, s, k, 0n) == RnDecision.decide.recover(rc, s, RnRecovery.Free{}, 0n) : RnDecision.Help}

law rec_redo_retries_with_a_note:
  for -pass: RnState.Reply
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, t, RnRecovery.Act.reply(RnRecovery.Redo{}, pass), False{}) == RunModel.then_if(Nat.is_lt(RnDecision.At.notes(t), RnDecision.Lim.notes(l)), RnDecision.DoNote{}, RnDecision.DoFail{}) : RnDecision.Then}

law rec_leak_rebuilt_is_calls:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for kept: Bool
  for r: RnRecovery.Rec
  {RnRecovery.Rec.step(rc, RnRecovery.Leak{True{}, h, kept}, r) == RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, r) : RnRecovery.Dec}

law rec_leak_row_starts_at_one:
  for +lg: Nat
  for +lk: Nat
  for +rd: Nat
  for +rp: Nat
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for other: {leak_note(k) == False{} : Bool}
  {RnRecovery.Rec.step(RnRecovery.RCfg{lg, 1n+lk, rd, rp}, RnRecovery.Leak{False{}, h, kept}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Leaks{}, 1n, same, last}} : RnRecovery.Dec}

def rec_helps(fuel: Nat, +rc: RnRecovery.RCfg, +o: RnRecovery.Out, d: RnRecovery.Dec) -> List<&2, RnDecision.Help>:
  match fuel:
    case 0n:
      [RnDecision.Help.of(d)]
    case 1n+f:
      match d:
        case RnRecovery.Dec{a, +r}:
          match a:
            case RnRecovery.Pass{}:
              [RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Pass{}, r})]
            case RnRecovery.Exec{}:
              [RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Exec{}, r})]
            case RnRecovery.Redo{}:
              RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Redo{}, r}) <> rec_helps(f, rc, o, RnRecovery.Rec.step(rc, o, r))
            case RnRecovery.Quit{}:
              [RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Quit{}, r})]
            case RnRecovery.Shrink{}:
              [RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Shrink{}, r})]
            case RnRecovery.Lower{}:
              [RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Lower{}, r})]

def rounds_of(r: RnRecovery.Rec) -> RnRecovery.Rec:
  match r:
    case RnRecovery.Rec{k, row, same, last}:
      RnRecovery.Rec{RnRecovery.Free{}, 0n, same, last}

def rounds.eq(eq: Bool, +same: Nat) -> Nat:
  match eq:
    case True{}:
      1n+same
    case False{}:
      1n

def rounds(+same: Nat, +last: Nat, +h: Nat) -> Nat:
  rounds.eq(Nat.is_eq(last, h), same)

law rec_leak_ladder_ends:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +x: Nat
  for other: {leak_note(k) == False{} : Bool}
  {rec_helps(1n+RnRecovery.RCfg.leak(rc), rc, RnRecovery.Leak{False{}, h, kept}, RnRecovery.Rec.step(rc, RnRecovery.Leak{False{}, h, kept}, RnRecovery.Rec{k, row, same, last})) == notes_then_quit(RnRecovery.RCfg.leak(rc), 0n) : List<&2, RnDecision.Help>} &
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Leak{False{}, h, kept}, RnRecovery.Rec{RnRecovery.Leaks{}, Nat.add(RnRecovery.RCfg.leak(rc), x), same, last})) == RnRecovery.Quit{} : RnRecovery.Act}

law rec_repeat_ladder_ends:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +x: Nat
  for +rep: {Nat.is_le(RnRecovery.RCfg.repeat(rc), rounds(same, last, h)) == True{} : Bool}
  for other: {loop_note(k) == False{} : Bool}
  {rec_helps(1n+RnRecovery.RCfg.redirect(rc), rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last})) == notes_then_quit(RnRecovery.RCfg.redirect(rc), 0n) : List<&2, RnDecision.Help>} &
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{RnRecovery.Loops{}, Nat.add(RnRecovery.RCfg.redirect(rc), x), same, last})) == RnRecovery.Quit{} : RnRecovery.Act}

def redirects(k: RnRecovery.Rk, +row: Nat) -> Nat:
  match k:
    case RnRecovery.Free{}:
      0n
    case RnRecovery.Longs{}:
      0n
    case RnRecovery.Leaks{}:
      0n
    case RnRecovery.Loops{}:
      row
    case RnRecovery.Empties{}:
      0n

def repeat_help.go(under: Bool, +n: Nat, +k: RnRecovery.Rk, +row: Nat, +same: Nat, +last: Nat) -> RnRecovery.Dec:
  match under:
    case True{}:
      RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Loops{}, 1n+n, same, last}}
    case False{}:
      RnRecovery.Dec{RnRecovery.Quit{}, RnRecovery.Rec{k, row, same, last}}

def repeat_help(+rd: Nat, +k: RnRecovery.Rk, +row: Nat, +same: Nat, +last: Nat) -> RnRecovery.Dec:
  repeat_help.go(Nat.is_lt(redirects(k, row), rd), redirects(k, row), k, row, same, last)

law rec_repeat_never_runs:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +rep: {Nat.is_le(RnRecovery.RCfg.repeat(rc), rounds(same, last, h)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}) == repeat_help(RnRecovery.RCfg.redirect(rc), k, row, same, last) : RnRecovery.Dec} &
  {RnRecovery.Rec.step(rc, RnRecovery.Leak{True{}, h, kept}, RnRecovery.Rec{k, row, same, last}) == repeat_help(RnRecovery.RCfg.redirect(rc), k, row, same, last) : RnRecovery.Dec}

law rec_help_reads_the_act:
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Exec{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Runs{} : RnDecision.Help} &
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Redoes{row} : RnDecision.Help} &
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Quit{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Quits{} : RnDecision.Help} &
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Pass{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Quits{} : RnDecision.Help} &
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Shrink{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Compacts{} : RnDecision.Help} &
  {RnDecision.Help.of(RnRecovery.Dec{RnRecovery.Lower{}, RnRecovery.Rec{k, row, same, last}}) == RnDecision.Lowers{row} : RnDecision.Help}

law rec_notes_keep_the_rounds:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  {rounds_of(RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Leak{False{}, h, kept}, RnRecovery.Rec{k, row, same, last}))) == RnRecovery.Rec{RnRecovery.Free{}, 0n, same, last} : RnRecovery.Rec} &
  ({Nat.is_le(RnRecovery.RCfg.repeat(rc), rounds(same, last, h)) == True{} : Bool} -> {rounds_of(RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}))) == RnRecovery.Rec{RnRecovery.Free{}, 0n, same, last} : RnRecovery.Rec}) &
  {rounds_of(RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{k, row, same, last}))) == RnRecovery.Rec{RnRecovery.Free{}, 0n, same, last} : RnRecovery.Rec}

law rec_redirect_row_starts_at_one:
  for +lg: Nat
  for +lk: Nat
  for +rd: Nat
  for +rp: Nat
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for rep: {RnRecovery.below(RnRecovery.again(same, last, h), rp) == False{} : Bool}
  for other: {loop_note(k) == False{} : Bool}
  {RnRecovery.Rec.step(RnRecovery.RCfg{lg, lk, 1n+rd, rp}, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Loops{}, 1n, same, last}} : RnRecovery.Dec}

law rec_user_breaks_the_row:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for same: Nat
  for +last: Nat
  {RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Said{}, RnRecovery.Rec{k, row, same, last})) == RnRecovery.Rec{k, row, 0n, last} : RnRecovery.Rec}

law rec_other_replies_pass:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  {RnRecovery.Rec.step(rc, RnRecovery.Noted{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Pass{}, RnRecovery.Rec{RnRecovery.Free{}, 0n, same, last}} : RnRecovery.Dec} &
  {RnRecovery.Rec.step(rc, RnRecovery.Said{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Pass{}, RnRecovery.Rec{k, row, 0n, last}} : RnRecovery.Dec} &
  {RnRecovery.Rec.step(rc, RnRecovery.Answer{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Pass{}, RnRecovery.Rec{RnRecovery.Free{}, 0n, 0n, last}} : RnRecovery.Dec} &
  {RnRecovery.Rec.step(rc, RnRecovery.Other{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Pass{}, RnRecovery.Rec{k, row, same, last}} : RnRecovery.Dec}

law rec_user_message_lets_calls_run:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for r: RnRecovery.Rec
  for two: {Nat.is_lt(1n, RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Dec.r(RnRecovery.Rec.step(rc, RnRecovery.Said{}, r)))) == RnRecovery.Exec{} : RnRecovery.Act}

law rec_notes_capped:
  for +rc: RnRecovery.RCfg
  for +os: List<&2, RnRecovery.Out>
  {RnRecovery.Rec.capped(rc, RnRecovery.Rec.run(rc, os)) == True{} : Bool}

law rec_never_runs_a_repeat:
  for +rc: RnRecovery.RCfg
  for +os: List<&2, RnRecovery.Out>
  {RnRecovery.below(RnRecovery.Rec.same(RnRecovery.Rec.run(rc, os)), Nat.max(RnRecovery.RCfg.repeat(rc), 1n)) == True{} : Bool}

law rec_stuck_gets_help:
  for +rc: RnRecovery.RCfg
  for o: RnRecovery.Out
  for r: RnRecovery.Rec
  {Bool.or(Bool.not(RnRecovery.Out.stuck(o)), RnRecovery.Act.helps(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, o, r)))) == True{} : Bool}

def passes(a: RnRecovery.Act) -> Bool:
  match a:
    case RnRecovery.Pass{}:
      True{}
    case RnRecovery.Exec{}:
      False{}
    case RnRecovery.Redo{}:
      False{}
    case RnRecovery.Quit{}:
      False{}
    case RnRecovery.Shrink{}:
      False{}
    case RnRecovery.Lower{}:
      False{}

law rec_stuck_never_passes:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +rebuilt: Bool
  for +h: Nat
  for +kept: Bool
  for +shrink: Bool
  for +lower: Bool
  {passes(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Leak{rebuilt, h, kept}, RnRecovery.Rec{k, row, same, last}))) == False{} : Bool} &
  {passes(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}))) == False{} : Bool} &
  {passes(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{k, row, same, last}))) == False{} : Bool} &
  {passes(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Think{shrink, lower}, RnRecovery.Rec{k, row, same, last}))) == False{} : Bool}

law rec_quit_fails:
  for +cfg: RnState.Cfg
  for -pass: RnState.Reply
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.call(cfg, RnRecovery.Act.reply(RnRecovery.Quit{}, pass), r, c, a, n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p} : RnState.St}

law rec_terms_exact:
  for +lo: Nat
  for +le: Nat
  for +rd: Nat
  for +rp: Nat
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +a: RnRecovery.Act
  for +r: RnRecovery.Rec
  for +m: Nat
  for +rb: Bool
  for +h: Nat
  for +kept: Bool
  for +sh: Bool
  for +lw: Bool
  {RnRecovery.RCfg.long(RnRecovery.RCfg{lo, le, rd, rp}) == lo : Nat} &
  {RnRecovery.RCfg.leak(RnRecovery.RCfg{lo, le, rd, rp}) == le : Nat} &
  {RnRecovery.RCfg.redirect(RnRecovery.RCfg{lo, le, rd, rp}) == rd : Nat} &
  {RnRecovery.RCfg.repeat(RnRecovery.RCfg{lo, le, rd, rp}) == rp : Nat} &
  {RnRecovery.Rec.same(RnRecovery.Rec{k, row, same, last}) == same : Nat} &
  {RnRecovery.Dec.act(RnRecovery.Dec{a, r}) == a : RnRecovery.Act} &
  {RnRecovery.Dec.r(RnRecovery.Dec{a, r}) == r : RnRecovery.Rec} &
  {RnRecovery.Rk.longs(RnRecovery.Free{}, row) == 0n : Nat} &
  {RnRecovery.Rk.longs(RnRecovery.Longs{}, row) == row : Nat} &
  {RnRecovery.Rk.longs(RnRecovery.Leaks{}, row) == 0n : Nat} &
  {RnRecovery.Rk.longs(RnRecovery.Loops{}, row) == 0n : Nat} &
  {RnRecovery.Rk.longs(RnRecovery.Empties{}, row) == 0n : Nat} &
  {RnRecovery.Rk.leaks(RnRecovery.Free{}, row) == 0n : Nat} &
  {RnRecovery.Rk.leaks(RnRecovery.Longs{}, row) == 0n : Nat} &
  {RnRecovery.Rk.leaks(RnRecovery.Leaks{}, row) == row : Nat} &
  {RnRecovery.Rk.leaks(RnRecovery.Loops{}, row) == 0n : Nat} &
  {RnRecovery.Rk.leaks(RnRecovery.Empties{}, row) == 0n : Nat} &
  {RnRecovery.Rk.loops(RnRecovery.Free{}, row) == 0n : Nat} &
  {RnRecovery.Rk.loops(RnRecovery.Longs{}, row) == 0n : Nat} &
  {RnRecovery.Rk.loops(RnRecovery.Leaks{}, row) == 0n : Nat} &
  {RnRecovery.Rk.loops(RnRecovery.Loops{}, row) == row : Nat} &
  {RnRecovery.Rk.loops(RnRecovery.Empties{}, row) == 0n : Nat} &
  {RnRecovery.Rk.empties(RnRecovery.Free{}, row) == 0n : Nat} &
  {RnRecovery.Rk.empties(RnRecovery.Longs{}, row) == 0n : Nat} &
  {RnRecovery.Rk.empties(RnRecovery.Leaks{}, row) == 0n : Nat} &
  {RnRecovery.Rk.empties(RnRecovery.Loops{}, row) == 0n : Nat} &
  {RnRecovery.Rk.empties(RnRecovery.Empties{}, row) == row : Nat} &
  {RnRecovery.ran.same(True{}, m) == m : Nat} &
  {RnRecovery.ran.same(False{}, m) == 1n : Nat} &
  {RnRecovery.Out.stuck(RnRecovery.Leak{rb, h, kept}) == True{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Ran{h, kept}) == True{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Noted{}) == False{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Said{}) == False{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Answer{}) == False{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Other{}) == False{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Empty{}) == True{} : Bool} &
  {RnRecovery.Out.stuck(RnRecovery.Think{sh, lw}) == True{} : Bool}

law rec_capped_reads_the_row:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +lo: Nat
  for +le: Nat
  for +rd: Nat
  for +rp: Nat
  for +x: Nat
  for +y: Nat
  {RnRecovery.Rec.capped(rc, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Rk.capped(rc, k, row) : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Free{}, row) == True{} : Bool} &
  {RnRecovery.Rk.capped(RnRecovery.RCfg{Nat.add(x, y), le, rd, rp}, RnRecovery.Longs{}, x) == True{} : Bool} &
  {RnRecovery.Rk.capped(RnRecovery.RCfg{lo, le, rd, rp}, RnRecovery.Longs{}, 1n+lo) == True{} : Bool} &
  {RnRecovery.Rk.capped(RnRecovery.RCfg{lo, Nat.add(x, y), rd, rp}, RnRecovery.Leaks{}, x) == True{} : Bool} &
  {RnRecovery.Rk.capped(RnRecovery.RCfg{lo, le, Nat.add(x, y), rp}, RnRecovery.Loops{}, x) == True{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Empties{}, 0n) == True{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Empties{}, 1n) == True{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Empties{}, 2n) == True{} : Bool} &
  {RnRecovery.Rk.capped(rc, RnRecovery.Empties{}, 3n) == True{} : Bool}

law rec_below_is_less:
  for a: Nat
  for b: Nat
  {RnRecovery.below(a, b) == Nat.is_lt(a, b) : Bool}

law rec_again_counts_the_rounds:
  for +same: Nat
  for +last: Nat
  for +h: Nat
  {RnRecovery.again(same, last, h) == rounds(same, last, h) : Nat}

law rec_run_steps_each_reply:
  for +rc: RnRecovery.RCfg
  for +os: List<&2, RnRecovery.Out>
  for +o: RnRecovery.Out
  {RnRecovery.Rec.run(rc, Nil{}) == RnRecovery.Rec.init() : RnRecovery.Rec} &
  {RnRecovery.Rec.run(rc, List.append(&2, RnRecovery.Out, os, o <> Nil{})) == RnRecovery.Dec.r(RnRecovery.Rec.step(rc, o, RnRecovery.Rec.run(rc, os))) : RnRecovery.Rec}
