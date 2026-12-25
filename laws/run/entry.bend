import Base
import ../../bend/ffi_run.bend as FRn
import ../../bend/run/decision.bend as RnDecision
import ../../bend/run/recovery.bend as RnRecovery
import ../../bend/run/state.bend as RnState
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def run.lim_fits(l: RnDecision.Lim) -> Bool:
  match l:
    case RnDecision.Lim{rounds, wait, retries, notes, streams}:
      Bool.and(LawsBase.wire_fits(rounds), Bool.and(LawsBase.wire_fits(wait), Bool.and(LawsBase.wire_fits(retries), Bool.and(LawsBase.wire_fits(notes), LawsBase.wire_fits(streams)))))

def run.at_fits(t: RnDecision.At) -> Bool:
  match t:
    case RnDecision.At{attempt, notes, streams, waited, compacted}:
      Bool.and(LawsBase.wire_fits(attempt), Bool.and(LawsBase.wire_fits(notes), Bool.and(LawsBase.wire_fits(streams), LawsBase.wire_fits(waited))))

def run.rcfg_fits(c: RnRecovery.RCfg) -> Bool:
  match c:
    case RnRecovery.RCfg{long, leak, redirect, repeat}:
      Bool.and(LawsBase.wire_fits(long), Bool.and(LawsBase.wire_fits(leak), Bool.and(LawsBase.wire_fits(redirect), LawsBase.wire_fits(repeat))))

def run.stuck_fits(s: RnDecision.Stuck) -> Bool:
  match s:
    case RnDecision.Thought{window, catalog, prompt, out, cuttable, lower}:
      Bool.and(Bool.and(LawsBase.wire_fits(window), LawsBase.wire_fits(catalog)), Bool.and(LawsBase.wire_fits(prompt), LawsBase.wire_fits(out)))
    case RnDecision.Leaked{}:
      True{}
    case RnDecision.Repeats{before}:
      LawsBase.wire_fits(before)
    case RnDecision.Emptied{}:
      True{}

def run.ask_fits(a: FRn.Ask) -> Bool:
  match a:
    case FRn.AskReply{l, t, reply, stream}:
      Bool.and(run.lim_fits(l), run.at_fits(t))
    case FRn.AskEnded{m}:
      True{}
    case FRn.AskPrepare{compacted, th}:
      True{}
    case FRn.AskCompact{over, got}:
      True{}
    case FRn.AskRound{l, count, stops, reset}:
      Bool.and(run.lim_fits(l), LawsBase.wire_fits(count))
    case FRn.AskRecover{rc, s, k, row}:
      Bool.and(run.rcfg_fits(rc), Bool.and(run.stuck_fits(s), LawsBase.wire_fits(row)))
    case FRn.AskPoll{retryable, failures, retries}:
      Bool.and(LawsBase.wire_fits(failures), LawsBase.wire_fits(retries))

def run.end_fits(e: RnDecision.End) -> Bool:
  match e:
    case RnDecision.EndStop{}:
      True{}
    case RnDecision.EndReset{}:
      True{}
    case RnDecision.EndCapped{}:
      True{}
    case RnDecision.EndNext{count}:
      LawsBase.wire_fits(count)

def run.help_fits(h: RnDecision.Help) -> Bool:
  match h:
    case RnDecision.Runs{}:
      True{}
    case RnDecision.Redoes{row}:
      LawsBase.wire_fits(row)
    case RnDecision.Quits{}:
      True{}
    case RnDecision.Compacts{}:
      True{}
    case RnDecision.Lowers{row}:
      LawsBase.wire_fits(row)

law run_ffi_ask_round_trip:
  for +a: FRn.Ask
  for +rest: String
  for +h: {run.ask_fits(a) == True{} : Bool}
  {FRn.get_ask(FRn.put_ask(a, rest)) == Wr.Got{a, rest} : Wr.Dec<FRn.Ask>}

law run_ffi_ask_fits_witness:
  exs a: FRn.Ask
  {run.ask_fits(a) == True{} : Bool}

law run_ffi_answers:
  for +a: FRn.Ask
  for +h: {run.ask_fits(a) == True{} : Bool}
  {FRn.ffi(FRn.put_ask(a, "")) == FRn.answer(a) : String}

law run_ffi_refuses_left_over:
  for +a: FRn.Ask
  for +rest: String
  for +h: {run.ask_fits(a) == True{} : Bool}
  for +more: {String.is_empty(rest) == False{} : Bool}
  {FRn.ffi(FRn.put_ask(a, rest)) == Wr.err("run: input left over after the request") : String}

law run_ffi_left_over_witness:
  exs rest: String
  {String.is_empty(rest) == False{} : Bool}

law run_ffi_refuses_malformed:
  for +s: String
  for +bad: {FRn.get_ask(s) == Wr.Bad{} : Wr.Dec<FRn.Ask>}
  {FRn.ffi(s) == Wr.err("run: malformed request") : String}

law run_ffi_malformed_witness:
  exs s: String
  {FRn.get_ask(s) == Wr.Bad{} : Wr.Dec<FRn.Ask>}

law run_ffi_then_round_trip:
  for +x: RnDecision.Then
  for +rest: String
  {FRn.get_then(FRn.put_then(x, rest)) == Wr.Got{x, rest} : Wr.Dec<RnDecision.Then>}

law run_ffi_prepared_round_trip:
  for +x: RnDecision.Prepared
  for +rest: String
  {FRn.get_prepared(FRn.put_prepared(x, rest)) == Wr.Got{x, rest} : Wr.Dec<RnDecision.Prepared>}

law run_ffi_end_round_trip:
  for +x: RnDecision.End
  for +rest: String
  for +h: {run.end_fits(x) == True{} : Bool}
  {FRn.get_end(FRn.put_end(x, rest)) == Wr.Got{x, rest} : Wr.Dec<RnDecision.End>}

law run_ffi_help_round_trip:
  for +x: RnDecision.Help
  for +rest: String
  for +h: {run.help_fits(x) == True{} : Bool}
  {FRn.get_help(FRn.put_help(x, rest)) == Wr.Got{x, rest} : Wr.Dec<RnDecision.Help>}

law run_ffi_reply_round_trip:
  for +x: RnState.Reply
  for +rest: String
  {FRn.get_reply(FRn.put_reply(x, rest)) == Wr.Got{x, rest} : Wr.Dec<RnState.Reply>}

law run_ffi_answer_fits_witness:
  exs e: RnDecision.End
  exs x: RnDecision.Help
  {Bool.and(run.end_fits(e), run.help_fits(x)) == True{} : Bool}

def run_spell_lim(l: RnDecision.Lim, rest: String) -> String:
  match l:
    case RnDecision.Lim{rounds, wait, retries, notes, streams}:
      Wr.put_nat(rounds, Wr.put_nat(wait, Wr.put_nat(retries, Wr.put_nat(notes, Wr.put_nat(streams, rest)))))

def run_spell_at(t: RnDecision.At, rest: String) -> String:
  match t:
    case RnDecision.At{attempt, notes, streams, waited, compacted}:
      Wr.put_nat(attempt, Wr.put_nat(notes, Wr.put_nat(streams, Wr.put_nat(waited, Wr.put_bool(compacted, rest)))))

def run_spell_reply(x: RnState.Reply, rest: String) -> String:
  match x:
    case RnState.Plain{}:
      Wr.put_nat(0n, rest)
    case RnState.Calls{}:
      Wr.put_nat(1n, rest)
    case RnState.Deferred{}:
      Wr.put_nat(2n, rest)
    case RnState.Error{retryable, noted}:
      Wr.put_nat(3n, Wr.put_bool(retryable, Wr.put_bool(noted, rest)))
    case RnState.Overflow{cut}:
      Wr.put_nat(4n, Wr.put_bool(cut, rest))

def run_spell_ended(m: RnState.Ended, rest: String) -> String:
  match m:
    case RnState.Ended{text, calls}:
      Wr.put_bool(text, Wr.put_bool(calls, rest))

def run_spell_th(x: RnDecision.Th, rest: String) -> String:
  match x:
    case RnDecision.Under{}:
      Wr.put_nat(0n, rest)
    case RnDecision.Background{}:
      Wr.put_nat(1n, rest)
    case RnDecision.Blocking{}:
      Wr.put_nat(2n, rest)

def run_spell_got(x: RnState.Got, rest: String) -> String:
  match x:
    case RnState.Built{}:
      Wr.put_nat(0n, rest)
    case RnState.Kept{}:
      Wr.put_nat(1n, rest)
    case RnState.Broke{}:
      Wr.put_nat(2n, rest)

def run_spell_rcfg(c: RnRecovery.RCfg, rest: String) -> String:
  match c:
    case RnRecovery.RCfg{long, leak, redirect, repeat}:
      Wr.put_nat(long, Wr.put_nat(leak, Wr.put_nat(redirect, Wr.put_nat(repeat, rest))))

def run_spell_stuck(x: RnDecision.Stuck, rest: String) -> String:
  match x:
    case RnDecision.Thought{window, catalog, prompt, out, cuttable, lower}:
      Wr.put_nat(0n, Wr.put_nat(window, Wr.put_nat(catalog, Wr.put_nat(prompt, Wr.put_nat(out, Wr.put_bool(cuttable, Wr.put_bool(lower, rest)))))))
    case RnDecision.Leaked{}:
      Wr.put_nat(1n, rest)
    case RnDecision.Repeats{before}:
      Wr.put_nat(2n, Wr.put_nat(before, rest))
    case RnDecision.Emptied{}:
      Wr.put_nat(3n, rest)

def run_spell_rk(x: RnRecovery.Rk, rest: String) -> String:
  match x:
    case RnRecovery.Free{}:
      Wr.put_nat(0n, rest)
    case RnRecovery.Longs{}:
      Wr.put_nat(1n, rest)
    case RnRecovery.Leaks{}:
      Wr.put_nat(2n, rest)
    case RnRecovery.Loops{}:
      Wr.put_nat(3n, rest)
    case RnRecovery.Empties{}:
      Wr.put_nat(4n, rest)

def run_spell_ask(a: FRn.Ask, rest: String) -> String:
  match a:
    case FRn.AskReply{l, t, reply, stream}:
      Wr.put_nat(0n, run_spell_lim(l, run_spell_at(t, run_spell_reply(reply, Wr.put_bool(stream, rest)))))
    case FRn.AskEnded{m}:
      Wr.put_nat(1n, run_spell_ended(m, rest))
    case FRn.AskPrepare{compacted, th}:
      Wr.put_nat(2n, Wr.put_bool(compacted, run_spell_th(th, rest)))
    case FRn.AskCompact{over, got}:
      Wr.put_nat(3n, Wr.put_bool(over, run_spell_got(got, rest)))
    case FRn.AskRound{l, count, stops, reset}:
      Wr.put_nat(4n, run_spell_lim(l, Wr.put_nat(count, Wr.put_bool(stops, Wr.put_bool(reset, rest)))))
    case FRn.AskRecover{rc, s, k, row}:
      Wr.put_nat(5n, run_spell_rcfg(rc, run_spell_stuck(s, run_spell_rk(k, Wr.put_nat(row, rest)))))
    case FRn.AskPoll{retryable, failures, retries}:
      Wr.put_nat(6n, Wr.put_bool(retryable, Wr.put_nat(failures, Wr.put_nat(retries, rest))))

def run_spell_then(x: RnDecision.Then, rest: String) -> String:
  match x:
    case RnDecision.DoAnswer{}:
      Wr.put_nat(0n, rest)
    case RnDecision.DoTools{}:
      Wr.put_nat(1n, rest)
    case RnDecision.DoPoll{}:
      Wr.put_nat(2n, rest)
    case RnDecision.DoRetry{}:
      Wr.put_nat(3n, rest)
    case RnDecision.DoNote{}:
      Wr.put_nat(4n, rest)
    case RnDecision.DoCompact{}:
      Wr.put_nat(5n, rest)
    case RnDecision.DoFail{}:
      Wr.put_nat(6n, rest)
    case RnDecision.DoLate{}:
      Wr.put_nat(7n, rest)

def run_spell_prepared(x: RnDecision.Prepared, rest: String) -> String:
  match x:
    case RnDecision.Waits{}:
      Wr.put_nat(0n, rest)
    case RnDecision.Sends{background}:
      Wr.put_nat(1n, Wr.put_bool(background, rest))

def run_spell_end(x: RnDecision.End, rest: String) -> String:
  match x:
    case RnDecision.EndStop{}:
      Wr.put_nat(0n, rest)
    case RnDecision.EndReset{}:
      Wr.put_nat(1n, rest)
    case RnDecision.EndCapped{}:
      Wr.put_nat(2n, rest)
    case RnDecision.EndNext{count}:
      Wr.put_nat(3n, Wr.put_nat(count, rest))

def run_spell_help(x: RnDecision.Help, rest: String) -> String:
  match x:
    case RnDecision.Runs{}:
      Wr.put_nat(0n, rest)
    case RnDecision.Redoes{row}:
      Wr.put_nat(1n, Wr.put_nat(row, rest))
    case RnDecision.Quits{}:
      Wr.put_nat(2n, rest)
    case RnDecision.Compacts{}:
      Wr.put_nat(3n, rest)
    case RnDecision.Lowers{row}:
      Wr.put_nat(4n, Wr.put_nat(row, rest))

def run_spell_answer(a: FRn.Ask) -> String:
  match a:
    case FRn.AskReply{l, t, reply, stream}:
      run_spell_then(RnDecision.decide.reply(l, t, reply, stream), "")
    case FRn.AskEnded{m}:
      run_spell_reply(RnState.Ended.reply(m), "")
    case FRn.AskPrepare{compacted, th}:
      run_spell_prepared(RnDecision.decide.prepare(compacted, th), "")
    case FRn.AskCompact{over, got}:
      Wr.put_bool(RnDecision.decide.compact(over, got), "")
    case FRn.AskRound{l, count, stops, reset}:
      run_spell_end(RnDecision.decide.round(l, count, stops, reset), "")
    case FRn.AskRecover{rc, s, k, row}:
      run_spell_help(RnDecision.decide.recover(rc, s, k, row), "")
    case FRn.AskPoll{retryable, failures, retries}:
      Wr.put_bool(RnDecision.decide.poll(retryable, failures, retries), "")

law run_ffi_answers_spelled:
  for +a: FRn.Ask
  for fits: {run.ask_fits(a) == True{} : Bool}
  {FRn.ffi(run_spell_ask(a, "")) == run_spell_answer(a) : String}

law run_ffi_left_over_spelled:
  for +a: FRn.Ask
  for fits: {run.ask_fits(a) == True{} : Bool}
  for +c: Char
  for +t: String
  {FRn.ffi(run_spell_ask(a, SCon{c, t})) == Wr.err("run: input left over after the request") : String}

law run_ffi_unknown_ask:
  for +n: Nat
  for +rest: String
  {FRn.ffi(Wr.put_nat(7n+n, rest)) == Wr.err("run: malformed request") : String}

law run_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRn.ffi(s)) == False{} : Bool}
  exs a: FRn.Ask
  {(s, (run.ask_fits(a), FRn.ffi(s))) == (run_spell_ask(a, ""), (True{}, run_spell_answer(a))) : String & (Bool & String)}

law run_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FRn.ffi(s), Wr.err("run: malformed request")) == False{} : Bool}
  exs a: FRn.Ask
  exs rest: String
  {(s, run.ask_fits(a)) == (run_spell_ask(a, rest), True{}) : String & Bool}
