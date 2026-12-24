import Base
import ../../bend/ffi_run.bend as FRn
import ../../bend/retry.bend as R
import ../../bend/run/decision.bend as RnDecision
import ../../bend/run/measure.bend as RnMeasure
import ../../bend/run/request.bend as RnRequest
import ../../bend/run/state.bend as RnState
import ../../bend/run/step.bend as RnStep
import ../../bend/wire.bend as Wr
import ../../bend/run/recovery.bend as RnRecovery

law run_ends:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  for long: {List.length(&2, RnState.Ev, evs) == RnMeasure.bound(cfg) : Nat}
  for +more: List<&2, RnState.Ev>
  {RnState.done(RnStep.run(cfg, List.append(&2, RnState.Ev, evs, more))) == True{} : Bool}

law run_end_stays:
  for +cfg: RnState.Cfg
  for +s: RnState.St
  for ended: {RnState.done(s) == True{} : Bool}
  for +e: RnState.Ev
  {RnStep.step(cfg, s, e) == s : RnState.St}

law run_abort_ends_now:
  for +cfg: RnState.Cfg
  for +s: RnState.St
  for live: {RnState.done(s) == False{} : Bool}
  {RnState.St.ph(RnStep.step(cfg, s, RnState.Abort{})) == RnState.Aborted{} : RnState.Ph}

law run_live_never_waits:
  for +cfg: RnState.Cfg
  for +s: RnState.St
  for live: {RnState.done(s) == False{} : Bool}
  for +e: RnState.Ev
  {RnStep.step(cfg, s, e) == s : RnState.St} -> Empty

law run_rounds_capped:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  Or({RnState.failed(RnStep.run(cfg, evs)) == True{} : Bool}, {Nat.is_lt(RnMeasure.rounds(cfg, evs), Nat.max(RnState.Cfg.cap(cfg), 1n)) == True{} : Bool})

law run_rounds_fail_at_cap:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  Or({RnState.capped(RnStep.run(cfg, evs)) == False{} : Bool}, {RnMeasure.rounds(cfg, evs) == Nat.max(RnState.Cfg.cap(cfg), 1n) : Nat})

law run_polls_need_defers:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  Or({RnState.polled(RnStep.run(cfg, evs)) == False{} : Bool}, {RnMeasure.defers(cfg, evs) == 1n+RnState.Cfg.polls(cfg) : Nat})

law run_no_answer_is_an_error:
  for +cfg: RnState.Cfg
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.call(cfg, RnState.Ended.reply(RnState.Ended{False{}, False{}}), r, c, a, n, p) == RnStep.note(cfg, r, c, a, n, p) : RnState.St}

law run_calls_never_answer:
  for +cfg: RnState.Cfg
  for text: Bool
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.call(cfg, RnState.Ended.reply(RnState.Ended{text, True{}}), r, c, a, n, p) == RnState.St{RnState.Tools{}, r, c, a, n, p} : RnState.St}

law run_note_spends_no_retry:
  for +cfg: RnState.Cfg
  for retryable: Bool
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +m: Nat
  for +p: Nat
  {RnStep.call(cfg, RnState.Error{retryable, True{}}, r, c, a, 1n+m, p) == RnState.St{RnState.Prepare{}, r, c, a, m, RnState.Cfg.polls(cfg)} : RnState.St}

law run_note_fails_past_the_notes:
  for +cfg: RnState.Cfg
  for retryable: Bool
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +m: Nat
  for +p: Nat
  {RnStep.note(cfg, r, c, a, 1n+m, p) == RnState.St{RnState.Prepare{}, r, c, a, m, RnState.Cfg.polls(cfg)} : RnState.St} &
  {RnStep.note(cfg, r, c, a, 0n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, 0n, p} : RnState.St} &
  {RnStep.call(cfg, RnState.Error{retryable, True{}}, r, c, a, 0n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, 0n, p} : RnState.St}

law run_retry_spends_no_note:
  for +cfg: RnState.Cfg
  for +r: Nat
  for +c: Nat
  for +b: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.call(cfg, RnState.Error{True{}, False{}}, r, c, 1n+b, n, p) == RnState.St{RnState.Prepare{}, r, c, b, n, RnState.Cfg.polls(cfg)} : RnState.St}

law run_retry_fails_past_the_retries:
  for +cfg: RnState.Cfg
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +b: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.retry(cfg, True{}, r, c, 1n+b, n, p) == RnState.St{RnState.Prepare{}, r, c, b, n, RnState.Cfg.polls(cfg)} : RnState.St} &
  {RnStep.retry(cfg, True{}, r, c, 0n, n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, 0n, n, p} : RnState.St} &
  {RnStep.retry(cfg, False{}, r, c, a, n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p} : RnState.St} &
  {RnStep.call(cfg, RnState.Error{True{}, False{}}, r, c, 0n, n, p) == RnState.St{RnState.Failed{RnState.Model{}}, r, c, 0n, n, p} : RnState.St}

def counted_round(ph: RnState.Ph, e: RnState.Ev) -> Bool:
  match ph:
    case RnState.Tools{}:
      match e:
        case RnState.Abort{}:
          False{}
        case RnState.Go{reply, fin, got}:
          match fin:
            case RnState.Goes{}:
              True{}
            case RnState.Stops{}:
              False{}
            case RnState.Resets{}:
              True{}
    case RnState.Prepare{}:
      False{}
    case RnState.Call{}:
      False{}
    case RnState.Compact{over}:
      False{}
    case RnState.Answered{}:
      False{}
    case RnState.Aborted{}:
      False{}
    case RnState.Failed{why}:
      False{}

def spend(spent: Bool, r: Nat) -> Nat:
  match spent:
    case True{}:
      match r:
        case 0n:
          0n
        case 1n+q:
          q
    case False{}:
      r

law run_step_counts_rounds_down:
  for +cfg: RnState.Cfg
  for +s: RnState.St
  for +e: RnState.Ev
  {RnState.St.r(RnStep.step(cfg, s, e)) == spend(counted_round(RnState.St.ph(s), e), RnState.St.r(s)) : Nat}

law run_retry_sends_a_new_request:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  {RnRequest.fresh(RnRequest.Reqs.log(RnRequest.reqs(cfg, evs))) == True{} : Bool}

law run_cut_names_the_request:
  for -retryable: Bool
  for -fin: RnState.Fin
  for -got: RnState.Got
  for -pa: RnState.Ph
  for -ctx: Nat
  for -n: Nat
  for -note: Nat
  for -log: List<&2, RnRequest.Sent>
  {RnRequest.Reqs.step(RnState.Call{}, RnState.Go{RnState.Error{retryable, True{}}, fin, got}, pa, RnRequest.Reqs{ctx, n, note, log}) == RnRequest.Reqs{ctx, 1n+n, 1n+n, RnRequest.Cut{RnRequest.Req{ctx, note}} <> log} : RnRequest.Reqs}

law run_note_is_never_logged:
  for q: RnRequest.Req
  {RnRequest.logged(RnRequest.Req.lines(q)) == RnRequest.logged(RnRequest.Req.lines(RnRequest.Req{RnRequest.Req.ctx(q), 0n})) : List<&2, RnRequest.Line>}

law run_context_is_logged:
  for ctx: Nat
  for note: Nat
  {RnRequest.logged(RnRequest.Req.lines(RnRequest.Req{ctx, note})) == [RnRequest.Context{ctx}] : List<&2, RnRequest.Line>}

law run_note_is_read:
  for ctx: Nat
  for k: Nat
  {RnRequest.Req.lines(RnRequest.Req{ctx, 1n+k}) == [RnRequest.Context{ctx}, RnRequest.Note{1n+k}] : List<&2, RnRequest.Line>} &
  {RnRequest.Req.lines(RnRequest.Req{ctx, 0n}) == [RnRequest.Context{ctx}] : List<&2, RnRequest.Line>}

def same_req(a: RnRequest.Req, b: RnRequest.Req) -> Bool:
  match a b:
    case RnRequest.Req{c, m} RnRequest.Req{d, k}:
      Bool.and(Nat.is_eq(c, d), Nat.is_eq(m, k))

def sent_last_is(+q: RnRequest.Req, xs: List<&2, RnRequest.Sent>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case RnRequest.Sent{p} <> t:
      same_req(p, q)
    case RnRequest.Cut{p} <> t:
      sent_last_is(q, t)

def cuts_name_sends(xs: List<&2, RnRequest.Sent>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case RnRequest.Sent{q} <> t:
      cuts_name_sends(t)
    case RnRequest.Cut{+q} <> +t:
      Bool.and(sent_last_is(q, t), cuts_name_sends(t))

law run_cut_names_the_last_sent:
  for +cfg: RnState.Cfg
  for evs: List<&2, RnState.Ev>
  {cuts_name_sends(RnRequest.Reqs.log(RnRequest.reqs(cfg, evs))) == True{} : Bool}

def in_call(ph: RnState.Ph) -> Bool:
  match ph:
    case RnState.Call{}:
      True{}
    case RnState.Prepare{}:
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

def resent(xs: List<&2, RnRequest.Sent>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case RnRequest.Sent{+q} <> +t:
      sent_last_is(q, t)
    case RnRequest.Cut{q} <> t:
      False{}

def resends(+cfg: RnState.Cfg, +evs: List<&2, RnState.Ev>, +e: RnState.Ev, +f: RnState.Ev) -> Bool:
  Bool.or(Bool.not(Bool.and(in_call(RnState.St.ph(RnStep.run(cfg, evs))), in_call(RnState.St.ph(RnStep.run(cfg, List.append(&2, RnState.Ev, evs, e <> f <> Nil{})))))), resent(RnRequest.Reqs.log(RnRequest.reqs(cfg, List.append(&2, RnState.Ev, evs, e <> f <> Nil{})))))

law run_retry_resends_the_request:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  for retryable: Bool
  for -fin: RnState.Fin
  for -got: RnState.Got
  for reply: RnState.Reply
  for -fin2: RnState.Fin
  for -got2: RnState.Got
  {resends(cfg, evs, RnState.Go{RnState.Error{retryable, False{}}, fin, got}, RnState.Go{reply, fin2, got2}) == True{} : Bool}

def sents(xs: List<&2, RnRequest.Sent>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case RnRequest.Sent{q} <> t:
      1n+sents(t)
    case RnRequest.Cut{q} <> t:
      sents(t)

def sends_one(pb: RnState.Ph, pa: RnState.Ph) -> Nat:
  match pb:
    case RnState.Prepare{}:
      match pa:
        case RnState.Call{}:
          1n
        case RnState.Prepare{}:
          0n
        case RnState.Compact{over}:
          0n
        case RnState.Tools{}:
          0n
        case RnState.Answered{}:
          0n
        case RnState.Aborted{}:
          0n
        case RnState.Failed{why}:
          0n
    case RnState.Call{}:
      0n
    case RnState.Compact{over}:
      0n
    case RnState.Tools{}:
      0n
    case RnState.Answered{}:
      0n
    case RnState.Aborted{}:
      0n
    case RnState.Failed{why}:
      0n

def calls_made(evs: List<&2, RnState.Ev>, +cfg: RnState.Cfg, +s: RnState.St) -> Nat:
  match evs:
    case Nil{}:
      0n
    case +e <> rest:
      +s2 = RnStep.step(cfg, s, e)
      Nat.add(calls_made(rest, cfg, s2), sends_one(RnState.St.ph(s), RnState.St.ph(s2)))

law run_every_call_is_logged:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  {sents(RnRequest.Reqs.log(RnRequest.reqs(cfg, evs))) == calls_made(evs, cfg, RnState.init(cfg)) : Nat}

def then_if(b: Bool, x: RnDecision.Then, y: RnDecision.Then) -> RnDecision.Then:
  match b:
    case True{}:
      x
    case False{}:
      y

law run_reply_answers_or_runs_tools:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, t, RnState.Plain{}, False{}) == RnDecision.DoAnswer{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Calls{}, False{}) == RnDecision.DoTools{} : RnDecision.Then}

law run_retry_budget:
  for +l: RnDecision.Lim
  for +i: Nat
  for +j: Nat
  for +k: Nat
  for +w: Nat
  for +c: Bool
  {RnDecision.decide.reply(l, RnDecision.At{1n+Nat.add(j, i), j, k, w, c}, RnState.Error{True{}, False{}}, False{}) == then_if(Nat.is_lt(i, RnDecision.Lim.retries(l)), RnDecision.DoRetry{}, RnDecision.DoFail{}) : RnDecision.Then}

law run_stream_budget:
  for +l: RnDecision.Lim
  for +i: Nat
  for +j: Nat
  for +k: Nat
  for +w: Nat
  for +c: Bool
  {RnDecision.decide.reply(l, RnDecision.At{1n+Nat.add(Nat.add(j, i), k), j, k, w, c}, RnState.Error{True{}, False{}}, True{}) == then_if(Nat.is_lt(k, RnDecision.Lim.streams(l)), RnDecision.DoRetry{}, RnDecision.decide.reply(l, RnDecision.At{1n+Nat.add(Nat.add(j, i), k), j, k, w, c}, RnState.Error{True{}, False{}}, False{})) : RnDecision.Then}

law run_stream_flag_ignored:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +retryable: Bool
  for +noted: Bool
  for +cut: Bool
  {RnDecision.decide.reply(l, t, RnState.Plain{}, True{}) == RnDecision.decide.reply(l, t, RnState.Plain{}, False{}) : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Calls{}, True{}) == RnDecision.decide.reply(l, t, RnState.Calls{}, False{}) : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Deferred{}, True{}) == RnDecision.decide.reply(l, t, RnState.Deferred{}, False{}) : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Error{retryable, noted}, Bool.not(RnDecision.Reply.cut(RnState.Error{retryable, noted}))) == RnDecision.decide.reply(l, t, RnState.Error{retryable, noted}, False{}) : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Overflow{cut}, True{}) == RnDecision.decide.reply(l, t, RnState.Overflow{cut}, False{}) : RnDecision.Then}

law run_unretryable_error_fails:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, t, RnState.Error{False{}, False{}}, False{}) == RnDecision.DoFail{} : RnDecision.Then}

law run_note_budget:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +retryable: Bool
  {RnDecision.decide.reply(l, t, RnState.Error{retryable, True{}}, False{}) == then_if(Nat.is_lt(RnDecision.At.notes(t), RnDecision.Lim.notes(l)), RnDecision.DoNote{}, RnDecision.DoFail{}) : RnDecision.Then}

law run_deferred_polls_until_deadline:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, t, RnState.Deferred{}, False{}) == then_if(Nat.is_lt(RnDecision.At.waited(t), RnDecision.Lim.wait(l)), RnDecision.DoPoll{}, RnDecision.DoLate{}) : RnDecision.Then}

law run_overflow_compacts_once:
  for +l: RnDecision.Lim
  for +a: Nat
  for +j: Nat
  for +k: Nat
  for +w: Nat
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, RnDecision.At{a, j, k, w, False{}}, RnState.Overflow{True{}}, False{}) == RnDecision.DoCompact{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, RnDecision.At{a, j, k, w, True{}}, RnState.Overflow{True{}}, False{}) == RnDecision.DoFail{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Overflow{False{}}, False{}) == RnDecision.DoFail{} : RnDecision.Then}

law run_message_reply:
  for text: Bool
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  {RnDecision.decide.reply(l, t, RnState.Ended.reply(RnState.Ended{text, True{}}), False{}) == RnDecision.DoTools{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Ended.reply(RnState.Ended{True{}, False{}}), False{}) == RnDecision.DoAnswer{} : RnDecision.Then} &
  {RnDecision.decide.reply(l, t, RnState.Ended.reply(RnState.Ended{False{}, False{}}), False{}) == then_if(Nat.is_lt(RnDecision.At.notes(t), RnDecision.Lim.notes(l)), RnDecision.DoNote{}, RnDecision.DoFail{}) : RnDecision.Then}

law run_prepare_follows_the_thresholds:
  for +compacted: Bool
  for +th: RnDecision.Th
  {RnDecision.decide.prepare(compacted, RnDecision.Under{}) == RnDecision.Sends{False{}} : RnDecision.Prepared} &
  {RnDecision.decide.prepare(True{}, th) == RnDecision.Sends{False{}} : RnDecision.Prepared} &
  {RnDecision.decide.prepare(False{}, RnDecision.Background{}) == RnDecision.Sends{True{}} : RnDecision.Prepared} &
  {RnDecision.decide.prepare(False{}, RnDecision.Blocking{}) == RnDecision.Waits{} : RnDecision.Prepared}

law run_compact_goes_on_with_room:
  for +over: Bool
  {RnDecision.decide.compact(over, RnState.Built{}) == True{} : Bool} &
  {RnDecision.decide.compact(over, RnState.Broke{}) == False{} : Bool} &
  {RnDecision.decide.compact(over, RnState.Kept{}) == Bool.not(over) : Bool}

law run_round_control_stops:
  for +l: RnDecision.Lim
  for +count: Nat
  for +reset: Bool
  {RnDecision.decide.round(l, count, True{}, reset) == RnDecision.EndStop{} : RnDecision.End}

law run_round_capped_at_max:
  for +l: RnDecision.Lim
  for +count: Nat
  for +reset: Bool
  for at: {Nat.is_le(RnDecision.Lim.rounds(l), 1n+count) == True{} : Bool}
  {RnDecision.decide.round(l, count, False{}, reset) == RnDecision.EndCapped{} : RnDecision.End}

law run_round_goes_on_below_max:
  for +l: RnDecision.Lim
  for +count: Nat
  for +below: {Nat.is_lt(1n+count, RnDecision.Lim.rounds(l)) == True{} : Bool}
  {RnDecision.decide.round(l, count, False{}, False{}) == RnDecision.EndNext{1n+count} : RnDecision.End} &
  {RnDecision.decide.round(l, count, False{}, True{}) == RnDecision.EndReset{} : RnDecision.End}

law run_prepare_compacted_reads_no_threshold:
  for +th: RnDecision.Th
  {RnDecision.decide.prepare(True{}, th) == RnDecision.decide.prepare(True{}, RnDecision.Under{}) : RnDecision.Prepared}

law run_round_counts_down:
  for +l: RnDecision.Lim
  for +count: Nat
  for +reset: Bool
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnState.St.r(RnStep.tools(RnDecision.Lim.cfg(l), RnDecision.fin.of(False{}, reset), RnDecision.Lim.r(l, count), c, a, n, p)) == RnDecision.Lim.r(l, 1n+count) : Nat}

def rust.noted_next(t: RnDecision.At) -> RnDecision.At:
  match t:
    case RnDecision.At{attempt, notes, streams, waited, compacted}:
      RnDecision.At{1n+attempt, 1n+notes, streams, 0n, compacted}

def rust.retried_next(t: RnDecision.At) -> RnDecision.At:
  match t:
    case RnDecision.At{attempt, notes, streams, waited, compacted}:
      RnDecision.At{1n+attempt, notes, streams, 0n, compacted}

law run_note_counts_down:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +r: Nat
  for +c: Nat
  for +p: Nat
  {RnState.St.n(RnStep.note(RnDecision.Lim.cfg(l), r, c, RnDecision.At.a(l, t), RnDecision.At.n(l, t), p)) == RnDecision.At.n(l, rust.noted_next(t)) : Nat}

law run_note_keeps_the_retries:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +r: Nat
  for +c: Nat
  for +p: Nat
  {RnState.St.a(RnStep.note(RnDecision.Lim.cfg(l), r, c, RnDecision.At.a(l, t), RnDecision.At.n(l, t), p)) == RnDecision.At.a(l, rust.noted_next(t)) : Nat}

law run_retry_counts_down:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +e: {Nat.is_le(1n+RnDecision.At.notes(t), RnDecision.At.attempt(t)) == True{} : Bool}
  for +r: Nat
  for +c: Nat
  for +p: Nat
  {RnState.St.a(RnStep.retry(RnDecision.Lim.cfg(l), True{}, r, c, RnDecision.At.a(l, t), RnDecision.At.n(l, t), p)) == RnDecision.At.a(l, rust.retried_next(t)) : Nat}

law run_retry_premise_witness:
  exs t: RnDecision.At
  {Nat.is_le(1n+RnDecision.At.notes(t), RnDecision.At.attempt(t)) == True{} : Bool}

law run_retry_keeps_the_notes:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +r: Nat
  for +c: Nat
  for +p: Nat
  {RnState.St.n(RnStep.retry(RnDecision.Lim.cfg(l), True{}, r, c, RnDecision.At.a(l, t), RnDecision.At.n(l, t), p)) == RnDecision.At.n(l, rust.retried_next(t)) : Nat}

def rust.within(l: RnDecision.Lim, t: RnDecision.At) -> Bool:
  match l:
    case RnDecision.Lim{rounds, wait, retries, most, streams}:
      match t:
        case RnDecision.At{+attempt, +notes, +spent, waited, compacted}:
          Bool.and(Nat.is_le(notes, most), Bool.and(Nat.is_le(1n+notes, attempt), Bool.and(Nat.is_le(Nat.sub(Nat.sub(attempt, 1n), notes), retries), Bool.and(Nat.is_le(waited, wait), Nat.is_le(spent, streams)))))

def rust.back(l: RnDecision.Lim, a: Nat, +n: Nat, p: Nat, c: Nat, +k: Nat) -> RnDecision.At:
  match l:
    case RnDecision.Lim{rounds, wait, retries, +most, +streams}:
      RnDecision.At{1n+Nat.add(Nat.sub(retries, a), Nat.sub(most, n)), Nat.sub(most, n), k, Nat.sub(wait, p), Nat.is_eq(c, 0n)}

law run_counts_lossless:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +w: {rust.within(l, t) == True{} : Bool}
  {rust.back(l, RnDecision.At.a(l, t), RnDecision.At.n(l, t), RnDecision.At.p(l, t), RnDecision.At.c(t), RnDecision.At.streams(t)) == t : RnDecision.At}

law run_counts_within_witness:
  exs l: RnDecision.Lim
  exs t: RnDecision.At
  {rust.within(l, t) == True{} : Bool}

law run_limits_terms_exact:
  for +r: Nat
  for +w: Nat
  for +a: Nat
  for +n: Nat
  for +s: Nat
  {RnDecision.Lim.rounds(RnDecision.Lim{r, w, a, n, s}) == r : Nat} & {RnDecision.Lim.wait(RnDecision.Lim{r, w, a, n, s}) == w : Nat} & {RnDecision.Lim.retries(RnDecision.Lim{r, w, a, n, s}) == a : Nat} & {RnDecision.Lim.notes(RnDecision.Lim{r, w, a, n, s}) == n : Nat} & {RnDecision.Lim.streams(RnDecision.Lim{r, w, a, n, s}) == s : Nat}

law run_counts_terms_exact:
  for +a: Nat
  for +n: Nat
  for +k: Nat
  for +w: Nat
  for +c: Bool
  {RnDecision.At.attempt(RnDecision.At{a, n, k, w, c}) == a : Nat} & {RnDecision.At.notes(RnDecision.At{a, n, k, w, c}) == n : Nat} & {RnDecision.At.streams(RnDecision.At{a, n, k, w, c}) == k : Nat} & {RnDecision.At.waited(RnDecision.At{a, n, k, w, c}) == w : Nat} & {RnDecision.At.compacted(RnDecision.At{a, n, k, w, c}) == c : Bool}

law run_rounds_lossless:
  for +l: RnDecision.Lim
  for +count: Nat
  for +w: {Nat.is_lt(count, RnDecision.Lim.rounds(l)) == True{} : Bool}
  {Nat.sub(Nat.sub(RnDecision.Lim.rounds(l), 1n), RnDecision.Lim.r(l, count)) == count : Nat}

law run_rounds_within_witness:
  exs l: RnDecision.Lim
  exs count: Nat
  {Nat.is_lt(count, RnDecision.Lim.rounds(l)) == True{} : Bool}

def rust.job(repoll: Bool, t: RnDecision.Then) -> R.Act:
  match repoll:
    case True{}:
      match t:
        case RnDecision.DoPoll{}:
          R.Poll{}
        case RnDecision.DoAnswer{}:
          R.Cancel{}
        case RnDecision.DoTools{}:
          R.Cancel{}
        case RnDecision.DoRetry{}:
          R.Cancel{}
        case RnDecision.DoNote{}:
          R.Cancel{}
        case RnDecision.DoCompact{}:
          R.Cancel{}
        case RnDecision.DoFail{}:
          R.Cancel{}
        case RnDecision.DoLate{}:
          R.Cancel{}
    case False{}:
      R.Cancel{}

def rust.later(t: RnDecision.Then) -> R.Act:
  match t:
    case RnDecision.DoPoll{}:
      R.Poll{}
    case RnDecision.DoAnswer{}:
      R.Cancel{}
    case RnDecision.DoTools{}:
      R.Cancel{}
    case RnDecision.DoRetry{}:
      R.Cancel{}
    case RnDecision.DoNote{}:
      R.Cancel{}
    case RnDecision.DoCompact{}:
      R.Cancel{}
    case RnDecision.DoFail{}:
      R.Cancel{}
    case RnDecision.DoLate{}:
      R.Cancel{}

law run_failed_poll_is_the_job_model:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +retryable: Bool
  for +failed: Nat
  for +budget: Nat
  for +gap: Nat
  {rust.job(RnDecision.decide.poll(retryable, failed, RnDecision.Lim.retries(l)), RnDecision.decide.reply(l, t, RnState.Deferred{}, False{})) == R.Step.act(R.step(RnDecision.Lim.retries(l), budget, R.Live{failed, RnDecision.At.p(l, t)}, R.Broke{retryable, gap})) : R.Act}

law run_deferred_reply_is_the_job_model:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +fails: Nat
  for +budget: Nat
  for +failed: Nat
  for +gap: Nat
  {rust.later(RnDecision.decide.reply(l, t, RnState.Deferred{}, False{})) == R.Step.act(R.step(fails, budget, R.Live{failed, RnDecision.At.p(l, t)}, R.Later{gap})) : R.Act}

law run_first_deferred_reply_is_the_job_model:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +fails: Nat
  for +gap: Nat
  {rust.later(RnDecision.decide.reply(l, t, RnState.Deferred{}, False{})) == R.Step.act(R.step(fails, RnDecision.At.p(l, t), R.NoJob{}, R.Later{gap})) : R.Act}

def rust.sat_wait(l: RnDecision.Lim, +cap: Nat) -> RnDecision.Lim:
  match l:
    case RnDecision.Lim{rounds, wait, retries, most, streams}:
      RnDecision.Lim{rounds, Nat.min(wait, cap), retries, most, streams}

def rust.sat_attempt(t: RnDecision.At, +cap: Nat) -> RnDecision.At:
  match t:
    case RnDecision.At{attempt, notes, streams, waited, compacted}:
      RnDecision.At{Nat.min(attempt, cap), notes, streams, waited, compacted}

law run_reply_saturates_the_wait:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +reply: RnState.Reply
  for +cap: Nat
  for +e: {Nat.is_lt(RnDecision.At.waited(t), cap) == True{} : Bool}
  {RnDecision.decide.reply(rust.sat_wait(l, cap), t, reply, False{}) == RnDecision.decide.reply(l, t, reply, False{}) : RnDecision.Then}

law run_reply_saturates_the_attempt:
  for +l: RnDecision.Lim
  for +t: RnDecision.At
  for +reply: RnState.Reply
  for +cap: Nat
  for +e: {Nat.is_lt(Nat.add(RnDecision.At.notes(t), RnDecision.Lim.retries(l)), cap) == True{} : Bool}
  {RnDecision.decide.reply(l, rust.sat_attempt(t, cap), reply, False{}) == RnDecision.decide.reply(l, t, reply, False{}) : RnDecision.Then}

law run_entry_example:
  {[FRn.ffi("5,3,2,2,5,3,4,3,"), FRn.ffi("5,3,2,2,5,3,4,2,"), FRn.ffi("0,250,600000,3,4,1,1,0,1,10,F2,F"), FRn.ffi("1,FF"), FRn.ffi("2,F2,"), FRn.ffi("3,F1,"), FRn.ffi("4,250,600000,3,4,1,7,FF"), FRn.ffi("6,T2,3,"), FRn.ffi("5,3,2,2,5,3,4,3,x"), FRn.ffi("7,")] == ["2,", "1,3,", "2,", "3,FT", "0,", "T", "3,8,", "T", Wr.err("run: input left over after the request"), Wr.err("run: malformed request")] : List<&2, String>}

law rec_calls_run:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for +kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for fresh: {RnRecovery.below(RnRecovery.again(same, last, h), RnRecovery.RCfg.repeat(rc)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Exec{}, RnRecovery.Rec{RnRecovery.Free{}, 0n, RnRecovery.ran.same(kept, RnRecovery.again(same, last, h)), h}} : RnRecovery.Dec}

law rec_repeat_redirects:
  for +rc: RnRecovery.RCfg
  for +h: Nat
  for kept: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for rep: {RnRecovery.below(RnRecovery.again(same, last, h), RnRecovery.RCfg.repeat(rc)) == False{} : Bool}
  for under: {RnRecovery.below(RnRecovery.Rk.loops(k, row), RnRecovery.RCfg.redirect(rc)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Loops{}, 1n+RnRecovery.Rk.loops(k, row), same, last}} : RnRecovery.Dec}

law rec_redo_is_noted:
  for -pass: RnState.Reply
  {RnRecovery.Act.reply(RnRecovery.Redo{}, pass) == RnState.Error{False{}, True{}} : RnState.Reply}

law run_state_terms_exact:
  for +cap: Nat
  for +polls: Nat
  for +retries: Nat
  for +notes: Nat
  for +ph: RnState.Ph
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnState.Cfg.cap(RnState.Cfg{cap, polls, retries, notes}) == cap : Nat} &
  {RnState.Cfg.polls(RnState.Cfg{cap, polls, retries, notes}) == polls : Nat} &
  {RnState.Cfg.retries(RnState.Cfg{cap, polls, retries, notes}) == retries : Nat} &
  {RnState.Cfg.notes(RnState.Cfg{cap, polls, retries, notes}) == notes : Nat} &
  {RnState.St.ph(RnState.St{ph, r, c, a, n, p}) == ph : RnState.Ph} &
  {RnState.St.r(RnState.St{ph, r, c, a, n, p}) == r : Nat} &
  {RnState.St.c(RnState.St{ph, r, c, a, n, p}) == c : Nat} &
  {RnState.St.a(RnState.St{ph, r, c, a, n, p}) == a : Nat} &
  {RnState.St.n(RnState.St{ph, r, c, a, n, p}) == n : Nat} &
  {RnState.St.p(RnState.St{ph, r, c, a, n, p}) == p : Nat}

law run_ends_terms_exact:
  for +over: Bool
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnState.done(RnState.St{RnState.Prepare{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.done(RnState.St{RnState.Call{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.done(RnState.St{RnState.Compact{over}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.done(RnState.St{RnState.Tools{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.done(RnState.St{RnState.Answered{}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.done(RnState.St{RnState.Aborted{}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.done(RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.done(RnState.St{RnState.Failed{RnState.Polls{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.done(RnState.St{RnState.Failed{RnState.Rounds{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.failed(RnState.St{RnState.Prepare{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Call{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Compact{over}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Tools{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Answered{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Aborted{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.failed(RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.failed(RnState.St{RnState.Failed{RnState.Polls{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.failed(RnState.St{RnState.Failed{RnState.Rounds{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.capped(RnState.St{RnState.Prepare{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Call{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Compact{over}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Tools{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Answered{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Aborted{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Failed{RnState.Polls{}}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.capped(RnState.St{RnState.Failed{RnState.Rounds{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.polled(RnState.St{RnState.Prepare{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Call{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Compact{over}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Tools{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Answered{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Aborted{}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Failed{RnState.Model{}}, r, c, a, n, p}) == False{} : Bool} &
  {RnState.polled(RnState.St{RnState.Failed{RnState.Polls{}}, r, c, a, n, p}) == True{} : Bool} &
  {RnState.polled(RnState.St{RnState.Failed{RnState.Rounds{}}, r, c, a, n, p}) == False{} : Bool}

law run_round_terms_exact:
  for +reset: Bool
  for +rounds: Nat
  for +wait: Nat
  for +retries: Nat
  for +notes: Nat
  for +streams: Nat
  {RnDecision.fin.of(True{}, reset) == RnState.Stops{} : RnState.Fin} &
  {RnDecision.fin.of(False{}, True{}) == RnState.Resets{} : RnState.Fin} &
  {RnDecision.fin.of(False{}, False{}) == RnState.Goes{} : RnState.Fin} &
  {RnDecision.Lim.cfg(RnDecision.Lim{rounds, wait, retries, notes, streams}) == RnState.Cfg{rounds, wait, retries, notes} : RnState.Cfg}

law run_reqs_terms_exact:
  for +ctx: Nat
  for +n: Nat
  for +note: Nat
  for +log: List<&2, RnRequest.Sent>
  {RnRequest.Reqs.ctx(RnRequest.Reqs{ctx, n, note, log}) == ctx : Nat} &
  {RnRequest.Reqs.n(RnRequest.Reqs{ctx, n, note, log}) == n : Nat} &
  {RnRequest.Reqs.note(RnRequest.Reqs{ctx, n, note, log}) == note : Nat} &
  {RnRequest.Reqs.log(RnRequest.Reqs{ctx, n, note, log}) == log : List<&2, RnRequest.Sent>} &
  {RnRequest.Req.ctx(RnRequest.Req{ctx, note}) == ctx : Nat} &
  {RnRequest.Req.note(RnRequest.Req{ctx, note}) == note : Nat}

law run_rounds_spend_the_budget:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  Or({RnState.failed(RnStep.run(cfg, evs)) == True{} : Bool}, {Nat.add(RnMeasure.rounds(cfg, evs), 1n+RnState.St.r(RnStep.run(cfg, evs))) == Nat.max(RnState.Cfg.cap(cfg), 1n) : Nat})

law run_defers_spend_the_polls:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  Or({in_call(RnState.St.ph(RnStep.run(cfg, evs))) == False{} : Bool}, {Nat.add(RnMeasure.defers(cfg, evs), RnState.St.p(RnStep.run(cfg, evs))) == RnState.Cfg.polls(cfg) : Nat})

def one_more(adds: Bool, +k: Nat) -> Nat:
  match adds:
    case True{}:
      1n+k
    case False{}:
      k

law run_rounds_count_each_round:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  for +e: RnState.Ev
  {RnMeasure.rounds(cfg, Nil{}) == 0n : Nat} &
  {RnMeasure.rounds(cfg, List.append(&2, RnState.Ev, evs, e <> Nil{})) == one_more(counted_round(RnState.St.ph(RnStep.run(cfg, evs)), e), RnMeasure.rounds(cfg, evs)) : Nat}

def defers_after(ph: RnState.Ph, e: RnState.Ev, +k: Nat) -> Nat:
  match ph:
    case RnState.Call{}:
      match e:
        case RnState.Abort{}:
          0n
        case RnState.Go{reply, fin, got}:
          match reply:
            case RnState.Deferred{}:
              1n+k
            case RnState.Plain{}:
              0n
            case RnState.Calls{}:
              0n
            case RnState.Error{retryable, noted}:
              0n
            case RnState.Overflow{cut}:
              0n
    case RnState.Prepare{}:
      0n
    case RnState.Compact{over}:
      0n
    case RnState.Tools{}:
      0n
    case RnState.Answered{}:
      k
    case RnState.Aborted{}:
      k
    case RnState.Failed{why}:
      k

law run_defers_count_each_reply:
  for +cfg: RnState.Cfg
  for +evs: List<&2, RnState.Ev>
  for +e: RnState.Ev
  {RnMeasure.defers(cfg, Nil{}) == 0n : Nat} &
  {RnMeasure.defers(cfg, List.append(&2, RnState.Ev, evs, e <> Nil{})) == defers_after(RnState.St.ph(RnStep.run(cfg, evs)), e, RnMeasure.defers(cfg, evs)) : Nat}

law run_resent_cut_is_not_fresh:
  for xs: List<&2, RnRequest.Sent>
  for +q: RnRequest.Req
  for +ys: List<&2, RnRequest.Sent>
  for +zs: List<&2, RnRequest.Sent>
  {RnRequest.fresh(List.append(&2, RnRequest.Sent, xs, RnRequest.Sent{q} <> List.append(&2, RnRequest.Sent, ys, RnRequest.Cut{q} <> zs))) == False{} : Bool}

law run_bound_exact:
  for +cap: Nat
  for +polls: Nat
  for +retries: Nat
  for +notes: Nat
  {RnMeasure.bound(RnState.Cfg{cap, polls, retries, notes}) == Nat.mul(Nat.max(cap, 1n), 2n+Nat.mul(2n+Nat.add(retries, notes), 2n+polls)) : Nat}
