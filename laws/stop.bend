import Base
import ../bend/stop.bend as S
import ../bend/ffi_stop.bend as FS
import ../bend/run/state.bend as RnState
import ../bend/run/step.bend as RnStep
import ../bend/run/recovery.bend as RnRecovery
import ../bend/run/decision.bend as RnDecision
import ../bend/run/request.bend as RnRequest
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/harness/stop.bend as StSpec

def pends(p: S.Pick) -> Bool:
  match p:
    case S.Stands{}:
      False{}
    case S.Goes{d}:
      match d:
        case S.LengthStop{}:
          False{}
        case S.EmptyStop{}:
          False{}
        case S.MarkupStop{}:
          False{}
        case S.PendingWork{}:
          True{}
    case S.Drops{}:
      False{}

def quits(a: RnRecovery.Act) -> Bool:
  match a:
    case RnRecovery.Pass{}:
      False{}
    case RnRecovery.Exec{}:
      False{}
    case RnRecovery.Redo{}:
      False{}
    case RnRecovery.Quit{}:
      True{}
    case RnRecovery.Shrink{}:
      False{}
    case RnRecovery.Lower{}:
      False{}

def is_some(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{t}:
      True{}

def sp_w_ask(a: FS.Ask, rest: String) -> String:
  match a:
    case FS.AskWalk{c, t, b, p, w, ca, pr, o, cu}:
      Wr.put_nat(0n, Wr.put_bool(c, Wr.put_bool(t, Wr.put_bool(b, Wr.put_bool(p, Wr.put_nat(w, Wr.put_nat(ca, Wr.put_nat(pr, Wr.put_nat(o, Wr.put_bool(cu, rest))))))))))
    case FS.AskRounds{m, d}:
      Wr.put_nat(1n, Wr.put_nat(m, Wr.put_nat(d, rest)))

def sp_w_pick(p: S.Pick) -> String:
  match p:
    case S.Stands{}:
      Wr.put_nat(0n, "")
    case S.Goes{d}:
      match d:
        case S.LengthStop{}:
          Wr.put_nat(1n, "")
        case S.EmptyStop{}:
          Wr.put_nat(2n, "")
        case S.MarkupStop{}:
          Wr.put_nat(3n, "")
        case S.PendingWork{}:
          Wr.put_nat(4n, "")
    case S.Drops{}:
      Wr.put_nat(5n, "")

def sp_w_round(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{t}:
      Wr.put_nat(1n, Wr.put_str(t, ""))

def sp_w_reply(a: FS.Ask) -> String:
  match a:
    case FS.AskWalk{c, t, b, p, +w, +ca, +pr, +o, cu}:
      sp_w_pick(StSpec.pick(StSpec.facts(c, t, b, p, w, ca, pr, o, cu)))
    case FS.AskRounds{m, d}:
      sp_w_round(StSpec.rounds(m, d))

def sp_fit(a: FS.Ask) -> Bool:
  match a:
    case FS.AskWalk{c, t, b, p, w, ca, pr, o, cu}:
      Bool.and(Bool.and(LawsBase.wire_fits(w), LawsBase.wire_fits(ca)), Bool.and(LawsBase.wire_fits(pr), LawsBase.wire_fits(o)))
    case FS.AskRounds{m, d}:
      Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(d))

def help_reply(h: RnDecision.Help, thought: Bool, pass: RnState.Reply) -> RnState.Reply:
  match h:
    case RnDecision.Runs{}:
      pass
    case RnDecision.Redoes{row}:
      RnState.Error{False{}, True{}}
    case RnDecision.Quits{}:
      RnState.Error{False{}, False{}}
    case RnDecision.Compacts{}:
      match thought:
        case True{}:
          RnState.Overflow{True{}}
        case False{}:
          pass
    case RnDecision.Lowers{row}:
      match thought:
        case True{}:
          RnState.Error{False{}, True{}}
        case False{}:
          pass

def go_reply(d: S.Dir, +rc: RnRecovery.RCfg, +k: RnRecovery.Rk, +row: Nat, +w: Nat, +ca: Nat, +pr: Nat, +o: Nat, cu: Bool, lo: Bool, pass: RnState.Reply) -> RnState.Reply:
  match d:
    case S.LengthStop{}:
      help_reply(RnDecision.decide.recover(rc, RnDecision.Thought{w, ca, pr, o, cu, lo}, k, row), True{}, pass)
    case S.EmptyStop{}:
      help_reply(RnDecision.decide.recover(rc, RnDecision.Emptied{}, k, row), False{}, pass)
    case S.MarkupStop{}:
      help_reply(RnDecision.decide.recover(rc, RnDecision.Leaked{}, k, row), False{}, pass)
    case S.PendingWork{}:
      RnState.Error{False{}, False{}}

def stop_reply(p: S.Pick, +f: S.Facts, +rc: RnRecovery.RCfg, +k: RnRecovery.Rk, +row: Nat, +w: Nat, +ca: Nat, +pr: Nat, +o: Nat, cu: Bool, lo: Bool) -> RnState.Reply:
  match p:
    case S.Stands{}:
      RnState.Ended.reply(RnState.Ended{S.Facts.text(f), False{}})
    case S.Goes{d}:
      go_reply(d, rc, k, row, w, ca, pr, o, cu, lo, RnState.Ended.reply(RnState.Ended{S.Facts.text(f), False{}}))
    case S.Drops{}:
      RnState.Ended.reply(RnState.Ended{S.Facts.text(f), False{}})

def retried(q: RnState.Reply) -> Bool:
  match q:
    case RnState.Plain{}:
      False{}
    case RnState.Calls{}:
      False{}
    case RnState.Deferred{}:
      False{}
    case RnState.Error{retryable, noted}:
      True{}
    case RnState.Overflow{cut}:
      True{}

def answered(ph: RnState.Ph) -> Bool:
  match ph:
    case RnState.Prepare{}:
      False{}
    case RnState.Call{}:
      False{}
    case RnState.Compact{over}:
      False{}
    case RnState.Tools{}:
      False{}
    case RnState.Answered{}:
      True{}
    case RnState.Aborted{}:
      False{}
    case RnState.Failed{why}:
      False{}

def answer.to(pa: RnState.Ph) -> Nat:
  match pa:
    case RnState.Prepare{}:
      0n
    case RnState.Call{}:
      0n
    case RnState.Compact{over}:
      0n
    case RnState.Tools{}:
      0n
    case RnState.Answered{}:
      1n
    case RnState.Aborted{}:
      0n
    case RnState.Failed{why}:
      0n

def answer.at(pb: RnState.Ph, pa: RnState.Ph) -> Nat:
  match pb:
    case RnState.Prepare{}:
      answer.to(pa)
    case RnState.Call{}:
      answer.to(pa)
    case RnState.Compact{over}:
      answer.to(pa)
    case RnState.Tools{}:
      answer.to(pa)
    case RnState.Answered{}:
      0n
    case RnState.Aborted{}:
      0n
    case RnState.Failed{why}:
      0n

def answers.go(evs: List<&2, RnState.Ev>, +cfg: RnState.Cfg, +s: RnState.St) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> rest:
      +s2 = RnStep.step(cfg, s, e)
      Nat.add(answer.at(RnState.St.ph(s), RnState.St.ph(s2)), answers.go(rest, cfg, s2))

law stop_walk_refines:
  for +f: S.Facts
  {S.walk(f) == StSpec.pick(f) : S.Pick}

law stop_empty_continues:
  for b: Bool
  for p: Bool
  for sp: Bool
  for cu: Bool
  {S.walk(S.Facts{False{}, False{}, b, p, sp, cu}) == S.Goes{S.EmptyStop{}} : S.Pick}

law stop_markup_continues:
  for p: Bool
  for sp: Bool
  for cu: Bool
  {S.walk(S.Facts{False{}, True{}, True{}, p, sp, cu}) == S.Goes{S.MarkupStop{}} : S.Pick}

law stop_pending_pauses:
  for sp: Bool
  for cu: Bool
  {S.walk(S.Facts{False{}, True{}, False{}, True{}, sp, cu}) == S.Stands{} : S.Pick}

law stop_reply_stands:
  for sp: Bool
  for cu: Bool
  {S.walk(S.Facts{False{}, True{}, False{}, False{}, sp, cu}) == S.Stands{} : S.Pick} &
  {FS.ffi("0,FTFF0,0,0,0,F") == "0," : String}

law stop_pending_never_continues:
  for +f: S.Facts
  {pends(S.walk(f)) == False{} : Bool}

law stop_walk_example:
  {[S.walk(S.Facts{False{}, True{}, False{}, False{}, False{}, False{}}), S.walk(S.Facts{False{}, True{}, False{}, True{}, False{}, False{}}), S.walk(S.Facts{False{}, False{}, False{}, True{}, False{}, False{}}), S.walk(S.Facts{True{}, True{}, False{}, False{}, False{}, True{}}), S.walk(S.Facts{True{}, True{}, False{}, False{}, True{}, True{}}), S.walk(S.Facts{True{}, True{}, False{}, False{}, True{}, False{}}), S.walk(S.Facts{True{}, False{}, False{}, False{}, False{}, False{}}), S.walk(S.Facts{False{}, True{}, True{}, False{}, False{}, False{}})] == [S.Stands{}, S.Stands{}, S.Goes{S.EmptyStop{}}, S.Stands{}, S.Goes{S.LengthStop{}}, S.Drops{}, S.Goes{S.LengthStop{}}, S.Goes{S.MarkupStop{}}] : List<&2, S.Pick>}

law stop_empty_example:
  {[RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Free{}, 0n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Empties{}, 0n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Empties{}, 2n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Empties{}, 3n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Empties{}, 100n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Emptied{}, RnRecovery.Longs{}, 3n)] == [RnDecision.Redoes{1n}, RnDecision.Redoes{1n}, RnDecision.Redoes{3n}, RnDecision.Quits{}, RnDecision.Quits{}, RnDecision.Redoes{1n}] : List<&2, RnDecision.Help>}

law stop_think_compacts:
  for +rc: RnRecovery.RCfg
  for lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  {RnRecovery.Rec.step(rc, RnRecovery.Think{True{}, lower}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Shrink{}, RnRecovery.Rec{k, row, same, last}} : RnRecovery.Dec}

law stop_think_never_fails_early:
  for +rc: RnRecovery.RCfg
  for +shrink: Bool
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for left: {StSpec.rung_left(shrink, lower, RnRecovery.Rk.longs(k, row), RnRecovery.RCfg.long(rc)) == True{} : Bool}
  {quits(RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Think{shrink, lower}, RnRecovery.Rec{k, row, same, last}))) == False{} : Bool}

law stop_think_gives_up:
  for +rc: RnRecovery.RCfg
  for +shrink: Bool
  for +lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for spent: {StSpec.rung_left(shrink, lower, RnRecovery.Rk.longs(k, row), RnRecovery.RCfg.long(rc)) == False{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Think{shrink, lower}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Quit{}, RnRecovery.Rec{k, row, same, last}} : RnRecovery.Dec}

law stop_think_lowers_once:
  for +rc: RnRecovery.RCfg
  for lower: Bool
  for +same: Nat
  for +last: Nat
  {RnRecovery.Dec.act(RnRecovery.Rec.step(rc, RnRecovery.Think{False{}, lower}, RnRecovery.Rec{RnRecovery.Longs{}, 1n+RnRecovery.RCfg.long(rc), same, last})) == RnRecovery.Quit{} : RnRecovery.Act}

law stop_lower_spends_a_note:
  for +cfg: RnState.Cfg
  for -pass: RnState.Reply
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +m: Nat
  for +p: Nat
  {RnStep.call(cfg, RnRecovery.Act.reply(RnRecovery.Lower{}, pass), r, c, a, 1n+m, p) == RnState.St{RnState.Prepare{}, r, c, a, m, RnState.Cfg.polls(cfg)} : RnState.St}

law stop_shrink_compacts_once:
  for +cfg: RnState.Cfg
  for -pass: RnState.Reply
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {RnStep.call(cfg, RnRecovery.Act.reply(RnRecovery.Shrink{}, pass), r, 1n+c, a, n, p) == RnState.St{RnState.Compact{True{}}, r, c, a, n, p} : RnState.St}

law stop_think_example:
  {[RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{262144n, 16384n, 48106n, 16384n, True{}, True{}}, RnRecovery.Free{}, 0n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{262144n, 16384n, 48106n, 16384n, True{}, True{}}, RnRecovery.Longs{}, 2n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{262144n, 16384n, 48106n, 16384n, True{}, True{}}, RnRecovery.Longs{}, 3n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{262144n, 16384n, 48106n, 16384n, True{}, True{}}, RnRecovery.Longs{}, 4n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{262144n, 16384n, 48106n, 16384n, True{}, False{}}, RnRecovery.Longs{}, 3n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{200000n, 64000n, 180000n, 15000n, True{}, True{}}, RnRecovery.Longs{}, 1n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{200000n, 64000n, 180000n, 15000n, False{}, True{}}, RnRecovery.Longs{}, 1n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{0n, 64000n, 180000n, 15000n, True{}, True{}}, RnRecovery.Free{}, 0n), RnDecision.decide.recover(RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnDecision.Thought{0n, 64000n, 180000n, 15000n, False{}, True{}}, RnRecovery.Free{}, 0n)] == [RnDecision.Redoes{1n}, RnDecision.Redoes{3n}, RnDecision.Lowers{4n}, RnDecision.Quits{}, RnDecision.Quits{}, RnDecision.Compacts{}, RnDecision.Redoes{2n}, RnDecision.Compacts{}, RnDecision.Redoes{1n}] : List<&2, RnDecision.Help>}

law stop_rounds_example:
  {[S.rounds(250n, 238n), S.rounds(250n, 239n), S.rounds(250n, 248n), S.rounds(3n, 2n), S.rounds(1n, 0n)] == [None{}, Some{"Harness note: 10 tool rounds remain in this turn (maxToolRounds 250). Use them for the remaining work; if the work cannot finish in them, end with a final answer that states what is done and exactly what remains."}, Some{"Harness note: 1 tool round remains in this turn (maxToolRounds 250). Use it for the remaining work; if the work cannot finish in it, end with a final answer that states what is done and exactly what remains."}, Some{"Harness note: no tool round remains in this turn (maxToolRounds 3): a tool call now ends the turn unfinished at the cap. End with a final answer that states what is done and exactly what remains."}, Some{"Harness note: no tool round remains in this turn (maxToolRounds 1): a tool call now ends the turn unfinished at the cap. End with a final answer that states what is done and exactly what remains."}] : List<&2, Maybe<&2, String>>}

law stop_rounds_quiet_while_many_left:
  for +d: Nat
  for +x: Nat
  {S.rounds(1n+Nat.add(d, 11n+x), d) == None{} : Maybe<&2, String>}

law stop_rounds_note_near_the_cap:
  for +d: Nat
  for +l: Nat
  for near: {Nat.is_le(l, 10n) == True{} : Bool}
  {is_some(S.rounds(1n+Nat.add(d, l), d)) == True{} : Bool}

law stop_rounds_note_once_none_left:
  for +m: Nat
  for +x: Nat
  {is_some(S.rounds(m, Nat.add(m, x))) == True{} : Bool}

law stop_texts_rust_example:
  {[S.rounds(3n, 0n), S.rounds(3n, 1n), S.rounds(3n, 2n)] == [Some{"Harness note: 2 tool rounds remain in this turn (maxToolRounds 3). Use them for the remaining work; if the work cannot finish in them, end with a final answer that states what is done and exactly what remains."}, Some{"Harness note: 1 tool round remains in this turn (maxToolRounds 3). Use it for the remaining work; if the work cannot finish in it, end with a final answer that states what is done and exactly what remains."}, Some{"Harness note: no tool round remains in this turn (maxToolRounds 3): a tool call now ends the turn unfinished at the cap. End with a final answer that states what is done and exactly what remains."}] : List<&2, Maybe<&2, String>>}

law stop_entry_decides:
  for +a: FS.Ask
  for h: {sp_fit(a) == True{} : Bool}
  {FS.ffi(sp_w_ask(a, "")) == sp_w_reply(a) : String}

law stop_entry_left_over:
  for +a: FS.Ask
  for +rest: String
  for h: {sp_fit(a) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FS.ffi(sp_w_ask(a, rest)) == Wr.err("stop: malformed request") : String}

law stop_entry_unknown:
  for +n: Nat
  for +rest: String
  {FS.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("stop: malformed request") : String}

law stop_entry_example:
  {[FS.ffi("0,FTFF0,0,0,0,F"), FS.ffi("0,FTFT0,0,0,0,F"), FS.ffi("0,TTFF262144,32768,69000,4096,T"), FS.ffi("0,TTFF200000,64000,180000,15000,T"), FS.ffi("0,TTFF200000,64000,180000,15000,F"), FS.ffi("0,TTFF0,32768,69000,4096,T"), FS.ffi("0,TTFF0,32768,69000,4096,F"), FS.ffi("0,TFFF262144,32768,69000,4096,T"), FS.ffi("1,250,1,"), FS.ffi("2,"), FS.ffi("1,250,1,x")] == ["0,", "0,", "0,", "1,", "5,", "1,", "5,", "1,", "0,", Wr.err("stop: malformed request"), Wr.err("stop: malformed request")] : List<&2, String>}

law stop_entry_premises_witness:
  {(sp_fit(FS.AskWalk{True{}, True{}, False{}, False{}, 9n, 8n, 7n, 6n, True{}}), (sp_fit(FS.AskRounds{1n, 0n}), String.is_empty("x"))) == (True{}, (True{}, False{})) : Bool & (Bool & Bool)}

law stop_stand_answers_once:
  for +cfg: RnState.Cfg
  for +f: S.Facts
  for stands: {S.walk(f) == S.Stands{} : S.Pick}
  for said: {S.Facts.text(f) == True{} : Bool}
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +cu: Bool
  for +lo: Bool
  for +fin: RnState.Fin
  for +got: RnState.Got
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  for +more: List<&2, RnState.Ev>
  {RnStep.run.go(RnState.Go{stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, p}) == RnState.St{RnState.Answered{}, r, c, a, n, p} : RnState.St} &
  {answers.go(RnState.Go{stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, p}) == 1n : Nat}

law stop_stand_sends_no_request:
  for +cfg: RnState.Cfg
  for +f: S.Facts
  for stands: {S.walk(f) == S.Stands{} : S.Pick}
  for said: {S.Facts.text(f) == True{} : Bool}
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +cu: Bool
  for +lo: Bool
  for +fin: RnState.Fin
  for +got: RnState.Got
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  for +more: List<&2, RnState.Ev>
  for +t: RnRequest.Reqs
  {RnRequest.reqs.go(RnState.Go{stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, p}, t) == t : RnRequest.Reqs}

law stop_whole_text_answers:
  for p: Bool
  for sp: Bool
  for cu: Bool
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +wc: Bool
  for +lo: Bool
  {S.walk(S.Facts{False{}, True{}, False{}, p, sp, cu}) == S.Stands{} : S.Pick} &
  {stop_reply(S.walk(S.Facts{False{}, True{}, False{}, p, sp, cu}), S.Facts{False{}, True{}, False{}, p, sp, cu}, rc, k, row, w, ca, pr, o, wc, lo) == RnState.Plain{} : RnState.Reply}

law stop_goes_never_answers:
  for +cfg: RnState.Cfg
  for +f: S.Facts
  for +d: S.Dir
  for goes: {S.walk(f) == S.Goes{d} : S.Pick}
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +cu: Bool
  for +lo: Bool
  for +fin: RnState.Fin
  for +got: RnState.Got
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +p: Nat
  {retried(stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo)) == True{} : Bool} &
  {answered(RnState.St.ph(RnStep.step(cfg, RnState.St{RnState.Call{}, r, c, a, n, p}, RnState.Go{stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo), fin, got}))) == False{} : Bool}

law stop_stand_example:
  {[stop_reply(S.walk(S.Facts{False{}, True{}, False{}, False{}, False{}, False{}}), S.Facts{False{}, True{}, False{}, False{}, False{}, False{}}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 0n, 0n, 0n, 0n, False{}, False{}), stop_reply(S.walk(S.Facts{False{}, True{}, False{}, True{}, False{}, False{}}), S.Facts{False{}, True{}, False{}, True{}, False{}, False{}}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 0n, 0n, 0n, 0n, False{}, False{}), stop_reply(S.walk(S.Facts{False{}, False{}, False{}, False{}, False{}, False{}}), S.Facts{False{}, False{}, False{}, False{}, False{}, False{}}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 0n, 0n, 0n, 0n, False{}, False{}), stop_reply(S.walk(S.Facts{False{}, False{}, False{}, False{}, False{}, False{}}), S.Facts{False{}, False{}, False{}, False{}, False{}, False{}}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Empties{}, 3n, 0n, 0n, 0n, 0n, False{}, False{})] == [RnState.Plain{}, RnState.Plain{}, RnState.Error{False{}, True{}}, RnState.Error{False{}, False{}}] : List<&2, RnState.Reply>}

law stop_verdict_exact:
  for +d: S.Dir
  for +f: S.Facts
  {S.verdict(d, f) == StSpec.verdict(d, f) : S.Verdict}

law stop_empty_redoes:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for under: {RnRecovery.below(RnRecovery.Rk.empties(k, row), StSpec.empty_cap()) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Empties{}, 1n+RnRecovery.Rk.empties(k, row), same, last}} : RnRecovery.Dec}

def spec_act_reply(a: RnRecovery.Act, pass: RnState.Reply) -> RnState.Reply:
  match a:
    case RnRecovery.Pass{}:
      pass
    case RnRecovery.Exec{}:
      RnState.Calls{}
    case RnRecovery.Redo{}:
      RnState.Error{False{}, True{}}
    case RnRecovery.Quit{}:
      RnState.Error{False{}, False{}}
    case RnRecovery.Shrink{}:
      RnState.Overflow{True{}}
    case RnRecovery.Lower{}:
      RnState.Error{False{}, True{}}

law stop_act_reply_exact:
  for a: RnRecovery.Act
  for pass: RnState.Reply
  {RnRecovery.Act.reply(a, pass) == spec_act_reply(a, pass) : RnState.Reply}

law stop_rec_init_exact:
  {RnRecovery.Rec.init() == RnRecovery.Rec{RnRecovery.Free{}, 0n, 0n, 0n} : RnRecovery.Rec}

law stop_think_notes:
  for +rc: RnRecovery.RCfg
  for lower: Bool
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for under: {RnRecovery.below(RnRecovery.Rk.longs(k, row), RnRecovery.RCfg.long(rc)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Think{False{}, lower}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Longs{}, 1n+RnRecovery.Rk.longs(k, row), same, last}} : RnRecovery.Dec}

law stop_think_lowers_last:
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +same: Nat
  for +last: Nat
  for +at: {Nat.is_eq(RnRecovery.Rk.longs(k, row), RnRecovery.RCfg.long(rc)) == True{} : Bool}
  {RnRecovery.Rec.step(rc, RnRecovery.Think{False{}, True{}}, RnRecovery.Rec{k, row, same, last}) == RnRecovery.Dec{RnRecovery.Lower{}, RnRecovery.Rec{RnRecovery.Longs{}, 1n+RnRecovery.Rk.longs(k, row), same, last}} : RnRecovery.Dec}

law stop_facts_terms_exact:
  for +cut: Bool
  for +text: Bool
  for +broken: Bool
  for +pending: Bool
  for +spent: Bool
  for +cuttable: Bool
  {S.Facts.cut(S.Facts{cut, text, broken, pending, spent, cuttable}) == cut : Bool} &
  {S.Facts.text(S.Facts{cut, text, broken, pending, spent, cuttable}) == text : Bool} &
  {S.Facts.broken(S.Facts{cut, text, broken, pending, spent, cuttable}) == broken : Bool} &
  {S.Facts.pending(S.Facts{cut, text, broken, pending, spent, cuttable}) == pending : Bool} &
  {S.Facts.spent(S.Facts{cut, text, broken, pending, spent, cuttable}) == spent : Bool} &
  {S.Facts.cuttable(S.Facts{cut, text, broken, pending, spent, cuttable}) == cuttable : Bool}
