import Base
import ../../bend/loop.bend as Lp
import ../../bend/ffi_loop.bend as FLp
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase
import ../../spec/loop/loop.bend as S

def lp_spell_cond(c: Lp.Cond, rest: String) -> String:
  match c:
    case Lp.NoCond{}:
      Wr.put_nat(0n, rest)
    case Lp.Until{cmd}:
      Wr.put_nat(1n, Wr.put_str(cmd, rest))
    case Lp.While{cmd}:
      Wr.put_nat(2n, Wr.put_str(cmd, rest))
    case Lp.Stated{u, t}:
      Wr.put_nat(3n, Wr.put_bool(u, Wr.put_str(t, rest)))

def lp_spell_evid(e: Lp.Evid, rest: String) -> String:
  match e:
    case Lp.Exited{code}:
      Wr.put_nat(0n, Wr.put_nat(code, rest))
    case Lp.NoStatus{}:
      Wr.put_nat(1n, rest)
    case Lp.TimedOut{}:
      Wr.put_nat(2n, rest)
    case Lp.SpawnFailed{}:
      Wr.put_nat(3n, rest)
    case Lp.Cancelled{}:
      Wr.put_nat(4n, rest)
    case Lp.Ruled{met}:
      Wr.put_nat(5n, Wr.put_bool(met, rest))
    case Lp.Unruled{}:
      Wr.put_nat(6n, rest)

def lp_spell_end(w: Lp.End, rest: String) -> String:
  match w:
    case Lp.Satisfied{}:
      Wr.put_nat(0n, rest)
    case Lp.CheckBroke{}:
      Wr.put_nat(1n, rest)
    case Lp.OutOfTurns{}:
      Wr.put_nat(2n, rest)
    case Lp.OutOfTime{}:
      Wr.put_nat(3n, rest)
    case Lp.TurnsFailed{}:
      Wr.put_nat(4n, rest)
    case Lp.OutOfBudget{}:
      Wr.put_nat(5n, rest)
    case Lp.Stopped{}:
      Wr.put_nat(6n, rest)

def lp_spell_phase(p: Lp.Phase, rest: String) -> String:
  match p:
    case Lp.Off{}:
      Wr.put_nat(0n, rest)
    case Lp.Armed{}:
      Wr.put_nat(1n, rest)
    case Lp.Turn{}:
      Wr.put_nat(2n, rest)
    case Lp.Judging{}:
      Wr.put_nat(3n, rest)
    case Lp.Paused{}:
      Wr.put_nat(4n, rest)
    case Lp.Ended{w}:
      Wr.put_nat(5n, lp_spell_end(w, rest))

def lp_spell_last(x: Lp.Last, rest: String) -> String:
  match x:
    case Lp.NoCheck{}:
      Wr.put_nat(0n, rest)
    case Lp.Check{at, ev}:
      Wr.put_nat(1n, Wr.put_nat(at, lp_spell_evid(ev, rest)))

def lp_spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def lp_spell_st(s: Lp.St, rest: String) -> String:
  match s:
    case Lp.St{p, i, l, d, c, b, f, z}:
      lp_spell_phase(p, Wr.put_nat(i, lp_spell_mnat(l, lp_spell_mnat(d, lp_spell_cond(c, Wr.put_str(b, Wr.put_nat(f, lp_spell_last(z, rest))))))))

def lp_spell_limit(lim: Lp.Limit, rest: String) -> String:
  match lim:
    case Lp.NoLimit{}:
      Wr.put_nat(0n, rest)
    case Lp.Count{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))
    case Lp.Span{ms}:
      Wr.put_nat(2n, Wr.put_nat(ms, rest))

def lp_spell_out(o: Lp.Out, rest: String) -> String:
  match o:
    case Lp.Ran{}:
      Wr.put_nat(0n, rest)
    case Lp.Errored{}:
      Wr.put_nat(1n, rest)

def lp_spell_mstr(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{t}:
      Wr.put_nat(1n, Wr.put_str(t, rest))

def lp_spell_ev(e: Lp.Ev, rest: String) -> String:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      Wr.put_nat(0n, lp_spell_limit(lim, lp_spell_cond(c, lp_spell_mstr(pr, Wr.put_nat(now, rest)))))
    case Lp.Stop{}:
      Wr.put_nat(1n, rest)
    case Lp.Abort{}:
      Wr.put_nat(2n, rest)
    case Lp.Prompt{t}:
      Wr.put_nat(3n, Wr.put_str(t, rest))
    case Lp.Settled{k, o, b, now, fu}:
      Wr.put_nat(4n, Wr.put_nat(k, lp_spell_out(o, Wr.put_bool(b, Wr.put_nat(now, Wr.put_bool(fu, rest))))))
    case Lp.Judged{k, ev, b, now, fu}:
      Wr.put_nat(5n, Wr.put_nat(k, lp_spell_evid(ev, Wr.put_bool(b, Wr.put_nat(now, Wr.put_bool(fu, rest))))))
    case Lp.Restart{}:
      Wr.put_nat(6n, rest)

def lp_spell_req(r: FLp.Req, rest: String) -> String:
  match r:
    case FLp.Step{s, e}:
      Wr.put_nat(0n, lp_spell_st(s, lp_spell_ev(e, rest)))
    case FLp.Verdict{u, ev}:
      Wr.put_nat(1n, Wr.put_bool(u, lp_spell_evid(ev, rest)))
    case FLp.Said{u, ev}:
      Wr.put_nat(2n, Wr.put_bool(u, lp_spell_evid(ev, rest)))
    case FLp.Classify{u, w, x, q, f}:
      Wr.put_nat(3n, Wr.put_bool(u, Wr.put_str(w, Wr.put_str(x, Wr.put_bool(q, Wr.put_bool(f, rest))))))

def lp_spell_act(a: Lp.Act, rest: String) -> String:
  match a:
    case Lp.Rest{}:
      Wr.put_nat(0n, rest)
    case Lp.Submit{i, t}:
      Wr.put_nat(1n, Wr.put_nat(i, Wr.put_str(t, rest)))
    case Lp.Adopt{i}:
      Wr.put_nat(2n, Wr.put_nat(i, rest))
    case Lp.Judge{i}:
      Wr.put_nat(3n, Wr.put_nat(i, rest))
    case Lp.Resume{i, t}:
      Wr.put_nat(4n, Wr.put_nat(i, Wr.put_str(t, rest)))
    case Lp.Report{w}:
      Wr.put_nat(5n, lp_spell_end(w, rest))
    case Lp.Defer{}:
      Wr.put_nat(6n, rest)

def lp_spell_verdict(v: Lp.Verdict, rest: String) -> String:
  match v:
    case Lp.Confirmed{}:
      Wr.put_nat(0n, rest)
    case Lp.Refuted{}:
      Wr.put_nat(1n, rest)
    case Lp.Broken{}:
      Wr.put_nat(2n, rest)
    case Lp.Unjudged{}:
      Wr.put_nat(3n, rest)

def lp_spell_stepped(r: Lp.St & Lp.Act) -> String:
  (s, a) = r
  lp_spell_st(s, lp_spell_act(a, ""))

def lp_spell_reply(r: FLp.Req) -> String:
  match r:
    case FLp.Step{s, e}:
      lp_spell_stepped(Lp.step(s, e))
    case FLp.Verdict{u, ev}:
      lp_spell_verdict(Lp.judge(u, ev), "")
    case FLp.Said{u, ev}:
      lp_spell_verdict(Lp.said(u, ev), "")
    case FLp.Classify{u, w, x, q, f}:
      lp_spell_cond(Lp.classify(u, w, x, q, f), "")

def lp_cond_fits(c: Lp.Cond) -> Bool:
  match c:
    case Lp.NoCond{}:
      True{}
    case Lp.Until{cmd}:
      LawsBase.wire_fits(String.length(cmd))
    case Lp.While{cmd}:
      LawsBase.wire_fits(String.length(cmd))
    case Lp.Stated{u, t}:
      LawsBase.wire_fits(String.length(t))

def lp_evid_fits(e: Lp.Evid) -> Bool:
  match e:
    case Lp.Exited{code}:
      LawsBase.wire_fits(code)
    case Lp.NoStatus{}:
      True{}
    case Lp.TimedOut{}:
      True{}
    case Lp.SpawnFailed{}:
      True{}
    case Lp.Cancelled{}:
      True{}
    case Lp.Ruled{met}:
      True{}
    case Lp.Unruled{}:
      True{}

def lp_last_fits(x: Lp.Last) -> Bool:
  match x:
    case Lp.NoCheck{}:
      True{}
    case Lp.Check{at, ev}:
      Bool.and(LawsBase.wire_fits(at), lp_evid_fits(ev))

def lp_mstr_fits(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{t}:
      LawsBase.wire_fits(String.length(t))

def lp_st_fits(s: Lp.St) -> Bool:
  match s:
    case Lp.St{p, i, l, d, c, b, f, z}:
      Bool.and(LawsBase.wire_fits(i), Bool.and(LawsBase.wire_mfits(l), Bool.and(LawsBase.wire_mfits(d), Bool.and(lp_cond_fits(c), Bool.and(LawsBase.wire_fits(String.length(b)), Bool.and(LawsBase.wire_fits(f), lp_last_fits(z)))))))

def lp_st_room(s: Lp.St) -> Bool:
  match s:
    case Lp.St{p, i, l, d, c, b, f, z}:
      Bool.and(LawsBase.wire_fits(1n+i), LawsBase.wire_fits(1n+f))

def lp_limit_fits(lim: Lp.Limit) -> Bool:
  match lim:
    case Lp.NoLimit{}:
      True{}
    case Lp.Count{n}:
      LawsBase.wire_fits(n)
    case Lp.Span{ms}:
      LawsBase.wire_fits(ms)

def lp_ev_fits(e: Lp.Ev) -> Bool:
  match e:
    case Lp.Enter{lim, c, pr, now}:
      Bool.and(lp_limit_fits(lim), Bool.and(lp_cond_fits(c), Bool.and(lp_mstr_fits(pr), LawsBase.wire_fits(now))))
    case Lp.Stop{}:
      True{}
    case Lp.Abort{}:
      True{}
    case Lp.Prompt{t}:
      LawsBase.wire_fits(String.length(t))
    case Lp.Settled{k, o, b, now, fu}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(now))
    case Lp.Judged{k, ev, b, now, fu}:
      Bool.and(LawsBase.wire_fits(k), Bool.and(lp_evid_fits(ev), LawsBase.wire_fits(now)))
    case Lp.Restart{}:
      True{}

def lp_req_fits(r: FLp.Req) -> Bool:
  match r:
    case FLp.Step{s, e}:
      Bool.and(lp_st_fits(s), lp_ev_fits(e))
    case FLp.Verdict{u, ev}:
      lp_evid_fits(ev)
    case FLp.Said{u, ev}:
      lp_evid_fits(ev)
    case FLp.Classify{u, w, x, q, f}:
      Bool.and(LawsBase.wire_fits(String.length(w)), LawsBase.wire_fits(String.length(x)))

law loop_ffi_decides:
  for +r: FLp.Req
  for h: {lp_req_fits(r) == True{} : Bool}
  {FLp.ffi(lp_spell_req(r, "")) == lp_spell_reply(r) : String}

def lp_entry_step(+s: Lp.St, +e: Lp.Ev, after: Lp.St, act: Lp.Act) -> Type:
  {lp_req_fits(FLp.Step{s, e}) == True{} : Bool} ->
  {FLp.ffi(lp_spell_req(FLp.Step{s, e}, "")) == lp_spell_stepped((after, act)) : String}

law loop_entry_blocked_control:
  for +i: Nat
  for +l: Maybe<&2, Nat>
  for +d: Maybe<&2, Nat>
  for +c: Lp.Cond
  for +b: String
  for +f: Nat
  for +x: Lp.Last
  for o: Lp.Out
  for ev: Lp.Evid
  for +now: Nat
  for +fu: Bool
  lp_entry_step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, o, True{}, now, fu},
    Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Defer{}) &
  lp_entry_step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, True{}, now, fu},
    Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Defer{}) &
  lp_entry_step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Stop{},
    Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) &
  lp_entry_step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Stop{},
    Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) &
  lp_entry_step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Abort{},
    Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}, Lp.Rest{}) &
  lp_entry_step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Abort{},
    Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}, Lp.Rest{}) &
  ({S.has_cond(c) == True{} : Bool} ->
    lp_entry_step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, Lp.Ran{}, False{}, now, fu},
      Lp.St{Lp.Judging{}, i, l, d, c, b, 0n, x}, Lp.Judge{i}))

law loop_ffi_spelled_left_over:
  for +r: FLp.Req
  for +rest: String
  for h: {lp_req_fits(r) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FLp.ffi(lp_spell_req(r, rest)) == Wr.err("loop: input left over") : String}

law loop_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FLp.ffi(s)) == False{} : Bool}
  exs r: FLp.Req
  {(s, (lp_req_fits(r), FLp.ffi(s))) == (lp_spell_req(r, ""), (True{}, lp_spell_reply(r))) : String & (Bool & String)}

law loop_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FLp.ffi(s), Wr.err("loop: malformed request")) == False{} : Bool}
  exs r: FLp.Req
  exs rest: String
  {(s, lp_req_fits(r)) == (lp_spell_req(r, rest), True{}) : String & Bool}

law loop_ffi_st_reads_spelled:
  for +s: Lp.St
  for +rest: String
  for h: {lp_st_fits(s) == True{} : Bool}
  {FLp.get_st(lp_spell_st(s, rest)) == Wr.Got{s, rest} : Wr.Dec<Lp.St>}

law loop_step_fits:
  for +s: Lp.St
  for +e: Lp.Ev
  for hs: {lp_st_fits(s) == True{} : Bool}
  for room: {lp_st_room(s) == True{} : Bool}
  for he: {lp_ev_fits(e) == True{} : Bool}
  {lp_st_fits(S.next(s, e)) == True{} : Bool}

law loop_ffi_example:
  {[FLp.ffi("0,0,0,0,0,0,0,0,0,0,1,3,1,3,abc1,3,fix5,"), FLp.ffi("0,3,1,1,3,0,1,3,abc3,fix0,0,5,1,0,0,F9,T"), FLp.ffi("0,2,1,1,2,0,0,3,fix0,0,4,1,0,F7,T"), FLp.ffi("1,T0,0,"), FLp.ffi("1,F0,0,"), FLp.ffi("1,T4,"), FLp.ffi("1,T0,2,"), FLp.ffi("1,F0,2,"), FLp.ffi("1,T0,127,"), FLp.ffi(""), FLp.ffi("0,0,0,0,0,0,0,0,0,7,"), FLp.ffi("2,"), FLp.ffi("1,T0,0,x")] == ["2,1,1,3,0,1,3,abc3,fix0,0,1,1,3,fix", "5,0,1,1,3,0,1,3,abc3,fix0,1,1,0,0,5,0,", "2,2,1,1,0,0,3,fix0,0,1,2,3,fix", "0,", "1,", "3,", "1,", "0,", "2,", "E loop: malformed request", "E loop: malformed request", "E loop: malformed request", "E loop: input left over"] : List<&2, String>}
