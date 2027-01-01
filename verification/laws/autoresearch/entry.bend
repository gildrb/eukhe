import Base
import ../../bend/wire.bend as Wr
import ../../bend/ffi_autoresearch.bend as FAr
import ../../bend/autoresearch/dec.bend as ArD
import ../../bend/autoresearch/line.bend as ArL
import ../../bend/autoresearch/state.bend as ArS
import ../../bend/autoresearch/step.bend as ArP
import ../../bend/autoresearch/stats.bend as ArT
import ../base.bend as LawsBase
import ./model.bend as ArM
import ../../spec/autoresearch/metric_line.bend as SL
import ../../spec/autoresearch/step.bend as SP

def ar_w_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def ar_w_mstr(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{t}:
      Wr.put_nat(1n, Wr.put_str(t, rest))

def ar_w_dir(d: ArS.Dir) -> Nat:
  match d:
    case ArS.Lower{}:
      0n
    case ArS.Higher{}:
      1n

def ar_w_mode(m: ArS.Mode) -> Nat:
  match m:
    case ArS.On{}:
      0n
    case ArS.Off{}:
      1n

def ar_w_status(t: ArS.Status) -> Nat:
  match t:
    case ArS.Keep{}:
      0n
    case ArS.Discard{}:
      1n
    case ArS.Crash{}:
      2n
    case ArS.Checks{}:
      3n

def ar_w_cfg(c: ArS.Cfg, rest: String) -> String:
  match c:
    case ArS.Cfg{a, b, m, u, d, sec, scope, off, max}:
      Wr.put_str(a, Wr.put_str(b, Wr.put_str(m, Wr.put_str(u, Wr.put_nat(ar_w_dir(d), LawsBase.wire_spell_strs(sec, LawsBase.wire_spell_strs(scope, LawsBase.wire_spell_strs(off, ar_w_mnat(max, rest)))))))))

def ar_w_ev(e: ArS.Ev) -> String:
  match e:
    case ArS.Init{c, fresh, harness}:
      Wr.put_nat(0n, ar_w_cfg(c, Wr.put_bool(fresh, Wr.put_bool(harness, ""))))
    case ArS.Begin{n}:
      Wr.put_nat(1n, Wr.put_nat(n, ""))
    case ArS.Line{t}:
      Wr.put_nat(2n, Wr.put_str(t, ""))
    case ArS.Finish{neg, code, timeout}:
      Wr.put_nat(3n, Wr.put_bool(neg, Wr.put_nat(code, Wr.put_bool(timeout, ""))))
    case ArS.Log{st, desc, why, devs}:
      Wr.put_nat(4n, Wr.put_nat(ar_w_status(st), Wr.put_str(desc, ar_w_mstr(why, Wr.put_nat(devs, "")))))
    case ArS.Flag{n, reason}:
      Wr.put_nat(5n, Wr.put_nat(n, Wr.put_str(reason, "")))
    case ArS.SetMode{m}:
      Wr.put_nat(6n, Wr.put_nat(ar_w_mode(m), ""))

def ar_w_req(q: FAr.Q) -> String:
  match q:
    case FAr.QEv{e}:
      ar_w_ev(e)
    case FAr.QSnap{}:
      Wr.put_nat(7n, "")

def ar_fits_str(+t: String) -> Bool:
  LawsBase.wire_fits(String.length(t))

def ar_fits_mnat(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{+n}:
      LawsBase.wire_fits(n)

def ar_fits_mstr(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{+t}:
      ar_fits_str(t)

def ar_fits_cfg(c: ArS.Cfg) -> Bool:
  match c:
    case ArS.Cfg{+a, +b, +m, +u, d, +sec, +scope, +off, max}:
      Bool.and(Bool.and(ar_fits_str(a), Bool.and(ar_fits_str(b), Bool.and(ar_fits_str(m), ar_fits_str(u)))), Bool.and(Bool.and(LawsBase.wire_strs_fit(sec), Bool.and(LawsBase.wire_strs_fit(scope), LawsBase.wire_strs_fit(off))), ar_fits_mnat(max)))

def ar_fits_ev(e: ArS.Ev) -> Bool:
  match e:
    case ArS.Init{c, fresh, harness}:
      ar_fits_cfg(c)
    case ArS.Begin{+n}:
      LawsBase.wire_fits(n)
    case ArS.Line{+t}:
      ar_fits_str(t)
    case ArS.Finish{neg, +code, timeout}:
      LawsBase.wire_fits(code)
    case ArS.Log{st, +desc, why, +devs}:
      Bool.and(ar_fits_str(desc), Bool.and(ar_fits_mstr(why), LawsBase.wire_fits(devs)))
    case ArS.Flag{+n, +reason}:
      Bool.and(LawsBase.wire_fits(n), ar_fits_str(reason))
    case ArS.SetMode{m}:
      True{}

def ar_fits(q: FAr.Q) -> Bool:
  match q:
    case FAr.QEv{e}:
      ar_fits_ev(e)
    case FAr.QSnap{}:
      True{}

def ar_w_eff(e: ArS.Eff) -> Nat:
  match e:
    case ArS.Nothing{}:
      0n
    case ArS.Commit{}:
      1n
    case ArS.Reset{}:
      2n

def ar_w_res(r: ArS.Res) -> String:
  match r:
    case ArS.Took{s2, e, stop}:
      Wr.put_nat(0n, Wr.put_nat(ar_w_eff(e), Wr.put_bool(stop, "")))
    case ArS.Refuse{t}:
      Wr.put_nat(1n, Wr.put_str(t, ""))

def ar_w_mcfg(m: Maybe<&2, ArS.Cfg>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{c}:
      Wr.put_nat(1n, ar_w_cfg(c, rest))

def ar_w_dec(d: ArD.Dec, rest: String) -> String:
  match d:
    case ArD.Dec{neg, ds, scale}:
      Wr.put_bool(neg, LawsBase.wire_spell_nats(ds, Wr.put_nat(scale, rest)))

def ar_w_mdec(m: Maybe<&2, ArD.Dec>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{d}:
      Wr.put_nat(1n, ar_w_dec(d, rest))

def ar_w_kvs.items(kvs: List<&2, ArL.Kv>, rest: String) -> String:
  match kvs:
    case Nil{}:
      rest
    case ArL.Kv{n, v} <> t:
      Wr.put_str(n, ar_w_dec(v, ar_w_kvs.items(t, rest)))

def ar_w_kvs(+kvs: List<&2, ArL.Kv>, rest: String) -> String:
  Wr.put_nat(List.length(&2, ArL.Kv, kvs), ar_w_kvs.items(kvs, rest))

def ar_w_mstatus(m: Maybe<&2, ArS.Status>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{t}:
      Wr.put_nat(1n, Wr.put_nat(ar_w_status(t), rest))

def ar_w_row(abandoned: Bool, r: ArS.Row, rest: String) -> String:
  match r:
    case ArS.Row{id, sg, st, m, ms, ps, fn, fl, desc}:
      Wr.put_nat(id, Wr.put_nat(sg, ar_w_mstatus(st, Wr.put_bool(abandoned, Wr.put_bool(fn, ar_w_mdec(m, ar_w_kvs(ms, Wr.put_bool(ps, Wr.put_bool(fl, Wr.put_str(desc, rest))))))))))

def ar_ended_abandoned(r: ArS.Row) -> Bool:
  match r:
    case ArS.Row{id, sg, st, m, ms, ps, fn, fl, desc}:
      Bool.not(ArS.has(st))

def ar_w_rows.items(rs: List<&2, ArS.Row>, rest: String) -> String:
  match rs:
    case Nil{}:
      rest
    case +r <> t:
      ar_w_row(ar_ended_abandoned(r), r, ar_w_rows.items(t, rest))

def ar_mpending(p: Maybe<&2, ArS.Pend>) -> Maybe<&2, Nat>:
  match p:
    case None{}:
      None{}
    case Some{ArS.Pend{id, kvs, fin}}:
      Some{id}

def ar_w_rows(+s: ArS.St, rest: String) -> String:
  match s:
    case ArS.St{+c, +seg, mode, +runs, pend}:
      match pend:
        case None{}:
          Wr.put_nat(ArM.ar_count_runs(runs), ar_w_rows.items(runs, rest))
        case Some{p}:
          Wr.put_nat(1n+ArM.ar_count_runs(runs), ar_w_rows.items(runs, ar_w_row(False{}, ArM.ar_row(c, seg, p, None{}, ""), rest)))

def ar_w_snap(+s: ArS.St) -> String:
  ar_w_mcfg(ArM.ar_cfg(s), Wr.put_nat(ArM.ar_seg(s), Wr.put_nat(ar_w_mode(ArM.ar_mode(s)), ar_w_rows(s, ar_w_mnat(ar_mpending(ArM.ar_pend(s)), ar_w_mdec(ArS.St.baseline(s), ar_w_mdec(ArS.St.best(s), Wr.put_nat(ArS.St.logged(s), ar_w_mnat(ArT.St.confidence(s), "")))))))))

def ar_next(+s: ArS.St, q: FAr.Q) -> ArS.St:
  match q:
    case FAr.QEv{e}:
      ArM.ar_after(ArP.step(s, e), s)
    case FAr.QSnap{}:
      s

def ar_reply(+s: ArS.St, q: FAr.Q) -> String:
  match q:
    case FAr.QEv{e}:
      ar_w_res(ArP.step(s, e))
    case FAr.QSnap{}:
      ar_w_snap(s)

def ar_malformed() -> String:
  Wr.err("autoresearch: malformed request")

law autoresearch_entry_answers:
  for +s: ArS.St
  for +q: FAr.Q
  for fits: {ar_fits(q) == True{} : Bool}
  {FAr.step(FAr.Live{s}, ar_w_req(q)) == (FAr.Live{ar_next(s, q)}, ar_reply(s, q)) : FAr.St & String}

def ar_answered(+s: ArS.St, +i: String) -> Type:
  {FAr.step(FAr.Live{s}, i) == (FAr.Live{s}, ar_malformed()) : FAr.St & String} | (&q: FAr.Q -> ({ar_w_req(q) == i : String} & {ar_fits(q) == True{} : Bool}))

law autoresearch_entry_exact:
  for +s: ArS.St
  for +i: String
  ar_answered(s, i)

law autoresearch_entry_open_example:
  {FAr.open("") == (FAr.Live{ArS.St{None{}, 0n, ArS.Off{}, Nil{}, None{}}}, "T") : FAr.St & String}

law autoresearch_entry_open_malformed_exact:
  for +c: Char
  for +t: String
  {FAr.open(SCon{c, t}) == (FAr.Refused{}, Wr.err("autoresearch: malformed open")) : FAr.St & String}

law autoresearch_entry_shut:
  for +i: String
  {FAr.step(FAr.Refused{}, i) == (FAr.Refused{}, Wr.err("autoresearch: the open was refused")) : FAr.St & String}

def ar_state(r: FAr.St & String) -> FAr.St:
  (st, reply) = r
  st

def ar_reply_of(r: FAr.St & String) -> String:
  (st, reply) = r
  reply

law autoresearch_refusal_keeps_state:
  for +s: ArS.St
  for +i: String
  for +t: String
  for refused: {ar_reply_of(FAr.step(FAr.Live{s}, i)) == Wr.put_nat(1n, Wr.put_str(t, "")) : String}
  {ar_state(FAr.step(FAr.Live{s}, i)) == FAr.Live{s} : FAr.St}

def ar_replies(qs: List<&2, FAr.Q>, +st: FAr.St) -> List<&2, String>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> rest:
      ar_reply_of(FAr.step(st, ar_w_req(q))) <> ar_replies(rest, ar_state(FAr.step(st, ar_w_req(q))))

def ar_feed(qs: List<&2, FAr.Q>, st: FAr.St) -> FAr.St:
  match qs:
    case Nil{}:
      st
    case q <> rest:
      ar_feed(rest, ar_state(FAr.step(st, ar_w_req(q))))

def ar_spec(qs: List<&2, FAr.Q>, +s: ArS.St) -> List<&2, String>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> rest:
      ar_reply(s, q) <> ar_spec(rest, ar_next(s, q))

def ar_fold(qs: List<&2, FAr.Q>, +s: ArS.St) -> ArS.St:
  match qs:
    case Nil{}:
      s
    case +q <> rest:
      ar_fold(rest, ar_next(s, q))

def ar_all_fit(qs: List<&2, FAr.Q>) -> Bool:
  match qs:
    case Nil{}:
      True{}
    case q <> rest:
      Bool.and(ar_fits(q), ar_all_fit(rest))

law autoresearch_step_is_model:
  for +qs: List<&2, FAr.Q>
  for fits: {ar_all_fit(qs) == True{} : Bool}
  {ar_replies(qs, ar_state(FAr.open(""))) == ar_spec(qs, ArS.St.empty()) : List<&2, String>} & {ar_feed(qs, ar_state(FAr.open(""))) == FAr.Live{ar_fold(qs, ArS.St.empty())} : FAr.St}

def ar_frozen(s: ArS.St, e: ArS.Ev) -> ArS.Res:
  SP.step(~ArD.Dec.cmp, ~ArL.metric, ~ArD.show, s, e)

def ar_retain(r: ArS.Res, e: ArS.Ev, rest: List<&2, FAr.Q>) -> List<&2, FAr.Q>:
  match r:
    case ArS.Took{next, eff, stop}:
      FAr.QEv{e} <> rest
    case ArS.Refuse{reason}:
      rest

def ar_accepted(qs: List<&2, FAr.Q>, +s: ArS.St) -> List<&2, FAr.Q>:
  match qs:
    case Nil{}:
      Nil{}
    case FAr.QSnap{} <> rest:
      ar_accepted(rest, s)
    case FAr.QEv{+e} <> rest:
      +r = ar_frozen(s, e)
      ar_retain(r, e, ar_accepted(rest, ArM.ar_after(r, s)))

def ar_frozen_end(qs: List<&2, FAr.Q>, +s: ArS.St) -> ArS.St:
  match qs:
    case Nil{}:
      s
    case FAr.QSnap{} <> rest:
      ar_frozen_end(rest, s)
    case FAr.QEv{e} <> rest:
      ar_frozen_end(rest, ArM.ar_after(ar_frozen(s, e), s))

def ar_took_reply(+reply: String) -> Bool:
  String.eq(reply, "0,0,F") || String.eq(reply, "0,0,T") || String.eq(reply, "0,1,F") || String.eq(reply, "0,1,T") || String.eq(reply, "0,2,F") || String.eq(reply, "0,2,T")

def ar_all_took(replies: List<&2, String>) -> Bool:
  match replies:
    case Nil{}:
      True{}
    case +reply <> rest:
      Bool.and(ar_took_reply(reply), ar_all_took(rest))

def ar_record(ok: Bool, e: ArS.Ev, rest: List<&2, FAr.Q>) -> List<&2, FAr.Q>:
  match ok:
    case True{}:
      FAr.QEv{e} <> rest
    case False{}:
      rest

def ar_journal(qs: List<&2, FAr.Q>, +st: FAr.St) -> List<&2, FAr.Q>:
  match qs:
    case Nil{}:
      Nil{}
    case FAr.QSnap{} <> rest:
      ar_journal(rest, ar_state(FAr.step(st, ar_w_req(FAr.QSnap{}))))
    case FAr.QEv{+e} <> rest:
      ar_record(ar_took_reply(ar_reply_of(FAr.step(st, ar_w_ev(e)))), e, ar_journal(rest, ar_state(FAr.step(st, ar_w_ev(e)))))

def ar_resume(+more: List<&2, FAr.Q>, +replayed: FAr.St, +running: FAr.St, -expected: ArS.St) -> Type:
  {replayed == FAr.Live{expected} : FAr.St} & {replayed == running : FAr.St} & {ar_replies(more, replayed) == ar_replies(more, running) : List<&2, String>} & {ar_feed(more, replayed) == ar_feed(more, running) : FAr.St}

def ar_recovery(+qs: List<&2, FAr.Q>, +accepted: List<&2, FAr.Q>, +st: FAr.St, -expected: ArS.St, +more: List<&2, FAr.Q>) -> Type:
  {ar_journal(qs, st) == accepted : List<&2, FAr.Q>} & {ar_all_took(ar_replies(accepted, st)) == True{} : Bool} & ar_resume(more, ar_feed(accepted, st), ar_feed(qs, st), expected)

law autoresearch_replay_accepted:
  for +history: List<&2, FAr.Q>
  for +more: List<&2, FAr.Q>
  for fits: {ar_all_fit(history) == True{} : Bool}
  ar_recovery(history, ar_accepted(history, ArS.St.empty()), ar_state(FAr.open("")), ar_frozen_end(history, ArS.St.empty()), more)

law autoresearch_entry_example:
  {ar_reply_of(FAr.open("")) == "T" : String} & {ar_replies([FAr.QEv{ArS.Begin{1n}}, FAr.QEv{ArS.Init{ArS.Cfg{"n", "g", "ms", "", ArS.Lower{}, [], [], [], Some{2n}}, False{}, True{}}}, FAr.QEv{ArS.Begin{1n}}, FAr.QEv{ArS.Line{"METRIC ms=1.5"}}, FAr.QEv{ArS.Finish{False{}, 0n, False{}}}, FAr.QEv{ArS.Log{ArS.Keep{}, "d", None{}, 0n}}, FAr.QSnap{}], ar_state(FAr.open(""))) == ["1,63,autoresearch: no experiment yet; call autoresearch.init() first", "0,0,F", "0,0,F", "0,0,F", "0,0,F", "0,1,F", "1,1,n1,g2,ms0,0,0,0,0,1,2,0,0,1,1,0,1,0,FT1,F2,1,5,1,0,TF1,d0,1,F2,1,5,1,1,F2,1,5,1,1,0,"] : List<&2, String>} & {[ar_reply_of(FAr.step(ar_state(FAr.open("")), "8,")), ar_reply_of(FAr.step(ar_state(FAr.open("")), "7,x")), ar_reply_of(FAr.step(FAr.Refused{}, "7,"))] == [ar_malformed(), ar_malformed(), Wr.err("autoresearch: the open was refused")] : List<&2, String>}

law metric_show_spec:
  for +d: ArD.Dec
  {ArD.show(d) == SL.value_text(d) : String}
