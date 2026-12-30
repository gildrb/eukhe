import Base
import ./state.bend as RnState
import ./step.bend as RnStep
import ./recovery.bend as RnRecovery

type Lim is Data:
  Lim{rounds: Nat, wait: Nat, retries: Nat, notes: Nat, streams: Nat}

def Lim.rounds(l: Lim) -> Nat:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      rounds

def Lim.wait(l: Lim) -> Nat:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      wait

def Lim.retries(l: Lim) -> Nat:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      retries

def Lim.notes(l: Lim) -> Nat:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      notes

def Lim.streams(l: Lim) -> Nat:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      streams

type At is Data:
  At{attempt: Nat, notes: Nat, streams: Nat, waited: Nat, compacted: Bool}

def At.attempt(t: At) -> Nat:
  match t:
    case At{attempt, notes, streams, waited, compacted}:
      attempt

def At.notes(t: At) -> Nat:
  match t:
    case At{attempt, notes, streams, waited, compacted}:
      notes

def At.streams(t: At) -> Nat:
  match t:
    case At{attempt, notes, streams, waited, compacted}:
      streams

def At.waited(t: At) -> Nat:
  match t:
    case At{attempt, notes, streams, waited, compacted}:
      waited

def At.compacted(t: At) -> Bool:
  match t:
    case At{attempt, notes, streams, waited, compacted}:
      compacted

def Lim.cfg(l: Lim) -> RnState.Cfg:
  match l:
    case Lim{rounds, wait, retries, notes, streams}:
      RnState.Cfg{rounds, wait, retries, notes}

def c.of(compacted: Bool) -> Nat:
  match compacted:
    case True{}:
      0n
    case False{}:
      1n

def At.c(t: At) -> Nat:
  c.of(At.compacted(t))

def At.spent(+t: At) -> Nat:
  Nat.sub(Nat.sub(At.attempt(t), 1n), At.notes(t))

def At.a(+l: Lim, +t: At) -> Nat:
  Nat.sub(Lim.retries(l), At.spent(t))

def At.n(+l: Lim, +t: At) -> Nat:
  Nat.sub(Lim.notes(l), At.notes(t))

def At.p(+l: Lim, +t: At) -> Nat:
  Nat.sub(Lim.wait(l), At.waited(t))

def Lim.r(+l: Lim, count: Nat) -> Nat:
  Nat.sub(Nat.sub(Lim.rounds(l), 1n), count)

type Then is Data:
  DoAnswer{}
  DoTools{}
  DoPoll{}
  DoRetry{}
  DoNote{}
  DoCompact{}
  DoFail{}
  DoLate{}

def Then.why(w: RnState.Why) -> Then:
  match w:
    case RnState.Model{}:
      DoFail{}
    case RnState.Polls{}:
      DoLate{}
    case RnState.Rounds{}:
      DoFail{}

def Then.prep(noted: Bool) -> Then:
  match noted:
    case True{}:
      DoNote{}
    case False{}:
      DoRetry{}

def Then.ph(noted: Bool, ph: RnState.Ph) -> Then:
  match ph:
    case RnState.Prepare{}:
      Then.prep(noted)
    case RnState.Call{}:
      DoPoll{}
    case RnState.Compact{over}:
      DoCompact{}
    case RnState.Tools{}:
      DoTools{}
    case RnState.Answered{}:
      DoAnswer{}
    case RnState.Aborted{}:
      DoFail{}
    case RnState.Failed{why}:
      Then.why(why)

def Reply.noted(r: RnState.Reply) -> Bool:
  match r:
    case RnState.Plain{}:
      False{}
    case RnState.Calls{}:
      False{}
    case RnState.Deferred{}:
      False{}
    case RnState.Error{retryable, noted}:
      noted
    case RnState.Overflow{cut}:
      False{}

def Reply.cut(r: RnState.Reply) -> Bool:
  match r:
    case RnState.Plain{}:
      False{}
    case RnState.Calls{}:
      False{}
    case RnState.Deferred{}:
      False{}
    case RnState.Error{retryable, noted}:
      Bool.and(retryable, Bool.not(noted))
    case RnState.Overflow{cut}:
      False{}

def Then.on_left(spent_out: Then, left: Nat) -> Then:
  match left:
    case 1n+gone:
      DoRetry{}
    case 0n:
      spent_out

def Then.on_stream(spent_out: Then, cut: Bool, streams: Nat, spent: Nat) -> Then:
  match cut:
    case True{}:
      Then.on_left(spent_out, Nat.sub(streams, spent))
    case False{}:
      spent_out

def decide.reply(+l: Lim, +t: At, +reply: RnState.Reply, stream: Bool) -> Then:
  +base = Then.ph(Reply.noted(reply), RnState.St.ph(RnStep.call(Lim.cfg(l), reply, 0n, At.c(t), At.a(l, t), At.n(l, t), At.p(l, t))))
  Then.on_stream(base, Bool.and(stream, Reply.cut(reply)), Lim.streams(l), At.streams(t))

type Th is Data:
  Under{}
  Background{}
  Blocking{}

def Th.blocks(th: Th) -> Bool:
  match th:
    case Under{}:
      False{}
    case Background{}:
      False{}
    case Blocking{}:
      True{}

def Th.background(th: Th) -> Bool:
  match th:
    case Under{}:
      False{}
    case Background{}:
      True{}
    case Blocking{}:
      False{}

type Prepared is Data:
  Waits{}
  Sends{background: Bool}

def Prepared.ph(background: Bool, ph: RnState.Ph) -> Prepared:
  match ph:
    case RnState.Compact{over}:
      Waits{}
    case RnState.Prepare{}:
      Sends{background}
    case RnState.Call{}:
      Sends{background}
    case RnState.Tools{}:
      Sends{background}
    case RnState.Answered{}:
      Sends{background}
    case RnState.Aborted{}:
      Sends{background}
    case RnState.Failed{why}:
      Sends{background}

def decide.prepare(+compacted: Bool, +th: Th) -> Prepared:
  Prepared.ph(Bool.and(Bool.not(compacted), Th.background(th)), RnState.St.ph(RnStep.prepare(RnState.Cfg{0n, 0n, 0n, 0n}, RnState.Overflow{Th.blocks(th)}, 0n, c.of(compacted), 0n, 0n)))

def Ph.goes(ph: RnState.Ph) -> Bool:
  match ph:
    case RnState.Prepare{}:
      True{}
    case RnState.Call{}:
      False{}
    case RnState.Compact{over}:
      False{}
    case RnState.Tools{}:
      False{}
    case RnState.Answered{}:
      False{}
    case RnState.Aborted{}:
      False{}
    case RnState.Failed{why}:
      False{}

def decide.compact(over: Bool, got: RnState.Got) -> Bool:
  Ph.goes(RnState.St.ph(RnStep.compact(RnState.Cfg{0n, 0n, 0n, 0n}, over, got, 0n, 0n, 0n, 0n, 0n)))

type End is Data:
  EndStop{}
  EndReset{}
  EndCapped{}
  EndNext{count: Nat}

def fin.of(stops: Bool, reset: Bool) -> RnState.Fin:
  match stops:
    case True{}:
      RnState.Stops{}
    case False{}:
      match reset:
        case True{}:
          RnState.Resets{}
        case False{}:
          RnState.Goes{}

def End.answered(fin: RnState.Fin) -> End:
  match fin:
    case RnState.Stops{}:
      EndStop{}
    case RnState.Resets{}:
      EndReset{}
    case RnState.Goes{}:
      EndStop{}

def End.ph(fin: RnState.Fin, count: Nat, ph: RnState.Ph) -> End:
  match ph:
    case RnState.Answered{}:
      End.answered(fin)
    case RnState.Prepare{}:
      EndNext{1n+count}
    case RnState.Failed{why}:
      EndCapped{}
    case RnState.Call{}:
      EndCapped{}
    case RnState.Compact{over}:
      EndCapped{}
    case RnState.Tools{}:
      EndCapped{}
    case RnState.Aborted{}:
      EndCapped{}

def decide.round(+l: Lim, +count: Nat, stops: Bool, reset: Bool) -> End:
  +fin = fin.of(stops, reset)
  End.ph(fin, count, RnState.St.ph(RnStep.tools(Lim.cfg(l), fin, Lim.r(l, count), 0n, 0n, 0n, 0n)))

type Stuck is Data:
  Thought{window: Nat, catalog: Nat, prompt: Nat, out: Nat, cuttable: Bool, lower: Bool}
  Leaked{}
  Repeats{before: Nat}
  Emptied{}

type Help is Data:
  Runs{}
  Redoes{row: Nat}
  Quits{}
  Compacts{}
  Lowers{row: Nat}

def Rec.row(r: RnRecovery.Rec) -> Nat:
  match r:
    case RnRecovery.Rec{k, row, same, last}:
      row

def Help.act(a: RnRecovery.Act, row: Nat) -> Help:
  match a:
    case RnRecovery.Exec{}:
      Runs{}
    case RnRecovery.Redo{}:
      Redoes{row}
    case RnRecovery.Quit{}:
      Quits{}
    case RnRecovery.Pass{}:
      Quits{}
    case RnRecovery.Shrink{}:
      Compacts{}
    case RnRecovery.Lower{}:
      Lowers{row}

def Help.of(d: RnRecovery.Dec) -> Help:
  match d:
    case RnRecovery.Dec{act, r}:
      Help.act(act, Rec.row(r))

def Stuck.out(s: Stuck) -> RnRecovery.Out:
  match s:
    case Thought{+window, +catalog, +prompt, +out, cuttable, lower}:
      RnRecovery.Think{RnRecovery.full(window, catalog, prompt, out, cuttable), lower}
    case Leaked{}:
      RnRecovery.Leak{False{}, 0n, False{}}
    case Repeats{before}:
      RnRecovery.Ran{0n, True{}}
    case Emptied{}:
      RnRecovery.Empty{}

def Stuck.same(s: Stuck) -> Nat:
  match s:
    case Thought{window, catalog, prompt, out, cuttable, lower}:
      0n
    case Leaked{}:
      0n
    case Repeats{before}:
      before
    case Emptied{}:
      0n

def decide.recover(+rc: RnRecovery.RCfg, +s: Stuck, k: RnRecovery.Rk, row: Nat) -> Help:
  Help.of(RnRecovery.rec.go(rc, Stuck.out(s), k, row, Stuck.same(s), 0n))

def decide.poll(retryable: Bool, failures: Nat, retries: Nat) -> Bool:
  Bool.and(retryable, Nat.is_lt(failures, retries))
