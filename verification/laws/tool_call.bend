import Base
import ../bend/tool_call.bend as Tc
import ../bend/ffi_tool_call.bend as FTc
import ../bend/wire.bend as Wr
import ../spec/harness/effect.bend as Sp

def tc_spell(e: Tc.Ev) -> String:
  match e:
    case Tc.Report{}:
      Wr.put_nat(0n, "")
    case Tc.End{t, a}:
      Wr.put_nat(1n, Wr.put_bool(t, Wr.put_bool(a, "")))

def tc_spell_open(first: Bool) -> String:
  Wr.put_bool(first, "")

def tc_state(r: FTc.St & String) -> FTc.St:
  (s, x) = r
  s

def tc_reply(r: FTc.St & String) -> String:
  (s, x) = r
  x

def tc_opened(first: Bool) -> FTc.St:
  tc_state(FTc.open(tc_spell_open(first)))

def tc_replies(es: List<&2, Tc.Ev>, +st: FTc.St) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      tc_reply(FTc.step(st, tc_spell(e))) <> tc_replies(rest, tc_state(FTc.step(st, tc_spell(e))))

def tc_open_spec(first: Bool) -> String:
  match first:
    case True{}:
      "0,"
    case False{}:
      "1,"

def tc_how_spec(t: Bool, a: Bool) -> String:
  match t a:
    case False{} False{}:
      "0,"
    case False{} True{}:
      "0,"
    case True{} True{}:
      "2,"
    case True{} False{}:
      "1,"

def tc_answer(ended: Bool, e: Tc.Ev) -> String:
  match ended:
    case False{}:
      match e:
        case Tc.Report{}:
          "0,"
        case Tc.End{t, a}:
          SCon{'2', SCon{',', tc_how_spec(t, a)}}
    case True{}:
      match e:
        case Tc.Report{}:
          "1,"
        case Tc.End{t, a}:
          "3,"

def tc_fed(es: List<&2, Tc.Ev>, st: FTc.St) -> FTc.St:
  match es:
    case Nil{}:
      st
    case e <> rest:
      tc_fed(rest, tc_state(FTc.step(st, tc_spell(e))))

def tc_settles(r: String) -> Bool:
  match r:
    case SNil{}:
      False{}
    case SCon{c, t}:
      match t:
        case SNil{}:
          False{}
        case SCon{d, u}:
          Bool.and(Char.is_eq(c, '2'), Char.is_eq(d, ','))

def tc_journaled.pick(b: Bool, r: String, rest: List<&2, String>) -> List<&2, String>:
  match b:
    case True{}:
      r <> rest
    case False{}:
      rest

def tc_journaled(rs: List<&2, String>) -> List<&2, String>:
  match rs:
    case Nil{}:
      Nil{}
    case +r <> rest:
      tc_journaled.pick(tc_settles(r), r, tc_journaled(rest))

def tc_journal(+first: Bool, es: List<&2, Tc.Ev>) -> List<&2, String>:
  tc_reply(FTc.open(tc_spell_open(first))) <> tc_journaled(tc_replies(es, tc_opened(first)))

def tc_ends(es: List<&2, Tc.Ev>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Tc.Report{}:
          tc_ends(rest)
        case Tc.End{t, a}:
          True{}

def tc_once(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def tc_kept(es: List<&2, Tc.Ev>, rs: List<&2, String>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Tc.Report{}:
          match rs:
            case Nil{}:
              Nil{}
            case r <> more:
              String.eq(r, "0,") <> tc_kept(rest, more)
        case Tc.End{t, a}:
          match rs:
            case Nil{}:
              Nil{}
            case r <> more:
              tc_kept(rest, more)

def tc_before_end(es: List<&2, Tc.Ev>, +ended: Bool) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Tc.Report{}:
          Bool.not(ended) <> tc_before_end(rest, ended)
        case Tc.End{t, a}:
          tc_before_end(rest, True{})

law tool_call_reply_by_history:
  for +first: Bool
  for +pre: List<&2, Tc.Ev>
  for +e: Tc.Ev
  {tc_reply(FTc.step(tc_fed(pre, tc_opened(first)), tc_spell(e))) == tc_answer(tc_ends(pre), e) : String}

law tool_call_open_exact:
  for +first: Bool
  {tc_reply(FTc.open(tc_spell_open(first))) == tc_open_spec(first) : String}

law stream_journals_two:
  for +first: Bool
  for +es: List<&2, Tc.Ev>
  {Nat.is_le(List.length(&2, String, tc_journal(first, es)), 2n) == True{} : Bool}

law stream_settles_once:
  for +first: Bool
  for +es: List<&2, Tc.Ev>
  {List.length(&2, String, tc_journaled(tc_replies(es, tc_opened(first)))) == tc_once(tc_ends(es)) : Nat}

law stream_settle_carries_all:
  for +first: Bool
  for +es: List<&2, Tc.Ev>
  {tc_kept(es, tc_replies(es, tc_opened(first))) == tc_before_end(es, False{}) : List<&2, Bool>}

def tc_bad_event() -> String:
  SCon{'E', SCon{' ', "tool_call: malformed event"}}

def tc_bad_open() -> String:
  SCon{'E', SCon{' ', "tool_call: malformed open"}}

def tc_refused() -> String:
  SCon{'E', SCon{' ', "tool_call: the open was refused"}}

def tc_raw_replies(xs: List<&2, String>, +st: FTc.St) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      tc_reply(FTc.step(st, x)) <> tc_raw_replies(rest, tc_state(FTc.step(st, x)))

def tc_refusals(xs: List<&2, String>) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      tc_refused() <> tc_refusals(rest)

law tool_call_entry_reads_only_events:
  for +c: Tc.C
  for +i: String
  for other: {String.eq(tc_reply(FTc.step(FTc.Call{c}, i)), tc_bad_event()) == False{} : Bool}
  exs e: Tc.Ev
  {i == tc_spell(e) : String}

law tool_call_entry_malformed_keeps:
  for +c: Tc.C
  for +i: String
  for bad: {String.eq(tc_reply(FTc.step(FTc.Call{c}, i)), tc_bad_event()) == True{} : Bool}
  {tc_state(FTc.step(FTc.Call{c}, i)) == FTc.Call{c} : FTc.St}

law tool_call_entry_open_reads_only_bools:
  for +i: String
  for other: {String.eq(tc_reply(FTc.open(i)), tc_bad_open()) == False{} : Bool}
  exs b: Bool
  {i == tc_spell_open(b) : String}

law tool_call_malformed_open_shuts:
  for +i: String
  for xs: List<&2, String>
  for bad: {String.eq(tc_reply(FTc.open(i)), tc_bad_open()) == True{} : Bool}
  {tc_raw_replies(xs, tc_state(FTc.open(i))) == tc_refusals(xs) : List<&2, String>}

law tool_call_entry_example:
  {[tc_reply(FTc.open("T")), tc_reply(FTc.open("F")), tc_reply(FTc.open("x"))] == ["0,", "1,", SCon{'E', SCon{' ', "tool_call: malformed open"}}] : List<&2, String>} & {[tc_reply(FTc.step(tc_opened(True{}), "0,")), tc_reply(FTc.step(tc_opened(True{}), "1,FF")), tc_reply(FTc.step(tc_opened(True{}), "1,TF")), tc_reply(FTc.step(tc_opened(True{}), "1,TT")), tc_reply(FTc.step(tc_opened(True{}), "2,")), tc_reply(FTc.step(tc_opened(True{}), "1,T")), tc_reply(FTc.step(tc_opened(True{}), "0,0,"))] == ["0,", "2,0,", "2,1,", "2,2,", SCon{'E', SCon{' ', "tool_call: malformed event"}}, SCon{'E', SCon{' ', "tool_call: malformed event"}}, SCon{'E', SCon{' ', "tool_call: malformed event"}}] : List<&2, String>} & {tc_replies([Tc.End{False{}, False{}}, Tc.Report{}, Tc.End{True{}, True{}}], tc_opened(False{})) == ["2,0,", "1,", "3,"] : List<&2, String>}

def tc_spell_replay(p: Tc.Replay, rest: String) -> String:
  match p:
    case Tc.Safe{}:
      Wr.put_nat(0n, rest)
    case Tc.Unsafe{}:
      Wr.put_nat(1n, rest)

def tc_spell_now(t: Tc.Now, rest: String) -> String:
  match t:
    case Tc.Gone{}:
      Wr.put_nat(0n, rest)
    case Tc.Offered{p}:
      Wr.put_nat(1n, tc_spell_replay(p, rest))

def tc_spell_gate(q: Tc.Gate) -> String:
  match q:
    case Tc.Enter{f, t}:
      Wr.put_nat(0n, Wr.put_bool(f, tc_spell_now(t, "")))
    case Tc.Recover{f, p, t}:
      Wr.put_nat(1n, Wr.put_bool(f, tc_spell_replay(p, tc_spell_now(t, ""))))
    case Tc.Stop{f, x, i}:
      Wr.put_nat(2n, Wr.put_bool(f, Wr.put_bool(x, Wr.put_bool(i, ""))))

def tc_spell_go(g: Tc.Go) -> String:
  match g:
    case Tc.Run{}:
      "0,"
    case Tc.Missing{}:
      "1,"
    case Tc.Unavailable{}:
      "2,"
    case Tc.Rerun{}:
      "3,"
    case Tc.Interrupted{}:
      "4,"
    case Tc.Aborted{}:
      "5,"
    case Tc.Abandoned{}:
      "6,"

def ef_answer(g: Tc.Go, +c: Bool, ph: Sp.Phase, r: Bool, n: Nat, s: Nat, x: Nat, p: Tc.Replay) -> Sp.World:
  match g:
    case Tc.Run{}:
      Sp.Wd{c, Sp.AtExecute{p}, True{}, 1n+n, s, Sp.early_add(c, x)}
    case Tc.Missing{}:
      Sp.Wd{c, ph, r, n, s, x}
    case Tc.Unavailable{}:
      Sp.Wd{c, Sp.Settled{Sp.intent_of(ph)}, False{}, n, 1n+s, x}
    case Tc.Rerun{}:
      Sp.Wd{c, ph, True{}, 1n+n, s, Sp.early_add(c, x)}
    case Tc.Interrupted{}:
      Sp.Wd{c, Sp.Settled{Sp.intent_of(ph)}, False{}, n, 1n+s, x}
    case Tc.Aborted{}:
      Sp.Wd{c, Sp.Settled{Sp.intent_of(ph)}, False{}, n, 1n+s, x}
    case Tc.Abandoned{}:
      Sp.Wd{c, Sp.Settled{Sp.intent_of(ph)}, False{}, n, 1n+s, x}

def ef_start(ph: Sp.Phase, +c: Bool, n: Nat, s: Nat, x: Nat, +t: Tc.Now) -> Sp.World:
  match ph:
    case Sp.NoTask{}:
      ef_answer(Tc.gate(Tc.Enter{c, t}), c, Sp.NoTask{}, False{}, n, s, x, Sp.policy(t))
    case Sp.AtCall{}:
      ef_answer(Tc.gate(Tc.Enter{c, t}), c, Sp.AtCall{}, False{}, n, s, x, Sp.policy(t))
    case Sp.AtExecute{+q}:
      ef_answer(Tc.gate(Tc.Recover{c, q, t}), c, Sp.AtExecute{q}, False{}, n, s, x, q)
    case Sp.Settled{q}:
      Sp.Wd{c, Sp.Settled{q}, False{}, n, s, x}

def ef_go(r: Bool, ph: Sp.Phase, c: Bool, n: Nat, s: Nat, x: Nat, t: Tc.Now) -> Sp.World:
  match r:
    case True{}:
      Sp.Wd{c, ph, True{}, n, s, x}
    case False{}:
      ef_start(ph, c, n, s, x, t)

def ef_commit(ph: Sp.Phase, c: Bool, r: Bool, n: Nat, s: Nat, x: Nat) -> Sp.World:
  match ph:
    case Sp.NoTask{}:
      Sp.Wd{True{}, Sp.AtCall{}, r, n, s, x}
    case Sp.AtCall{}:
      Sp.Wd{c, Sp.AtCall{}, r, n, s, x}
    case Sp.AtExecute{q}:
      Sp.Wd{c, Sp.AtExecute{q}, r, n, s, x}
    case Sp.Settled{q}:
      Sp.Wd{c, Sp.Settled{q}, r, n, s, x}

def ef_finish(r: Bool, c: Bool, ph: Sp.Phase, n: Nat, s: Nat, x: Nat) -> Sp.World:
  match r:
    case True{}:
      Sp.Wd{c, Sp.Settled{Sp.intent_of(ph)}, False{}, n, 1n+s, x}
    case False{}:
      Sp.Wd{c, ph, False{}, n, s, x}

def ef_abort(ph: Sp.Phase, +c: Bool, r: Bool, n: Nat, s: Nat, x: Nat, k: Bool) -> Sp.World:
  match ph:
    case Sp.NoTask{}:
      ef_answer(Tc.gate(Tc.Stop{c, k, False{}}), c, Sp.NoTask{}, r, n, s, x, Tc.Unsafe{})
    case Sp.AtCall{}:
      ef_answer(Tc.gate(Tc.Stop{c, k, False{}}), c, Sp.AtCall{}, r, n, s, x, Tc.Unsafe{})
    case Sp.AtExecute{q}:
      ef_answer(Tc.gate(Tc.Stop{c, k, True{}}), c, Sp.AtExecute{q}, r, n, s, x, Tc.Unsafe{})
    case Sp.Settled{q}:
      Sp.Wd{c, Sp.Settled{q}, r, n, s, x}

def ef_step(w: Sp.World, e: Sp.Ev) -> Sp.World:
  match w:
    case Sp.Wd{c, ph, r, n, s, x}:
      match e:
        case Sp.Delta{}:
          Sp.Wd{c, ph, r, n, s, x}
        case Sp.Commit{}:
          ef_commit(ph, c, r, n, s, x)
        case Sp.Start{t}:
          ef_go(r, ph, c, n, s, x, t)
        case Sp.Finish{}:
          ef_finish(r, c, ph, n, s, x)
        case Sp.Crash{}:
          Sp.Wd{c, ph, False{}, n, s, x}
        case Sp.Abort{k}:
          ef_abort(ph, c, r, n, s, x, k)

def ef_run(es: List<&2, Sp.Ev>, w: Sp.World) -> Sp.World:
  match es:
    case Nil{}:
      w
    case e <> rest:
      ef_run(rest, ef_step(w, e))

law tool_call_gate_is_spec:
  for +q: Tc.Gate
  {FTc.ffi(tc_spell_gate(q)) == tc_spell_go(Sp.gate_spec(q)) : String}

def tc_bad_gate() -> String:
  SCon{'E', SCon{' ', "tool_call: malformed gate"}}

law tool_call_gate_reads_only_questions:
  for +i: String
  for other: {String.eq(FTc.ffi(i), tc_bad_gate()) == False{} : Bool}
  exs q: Tc.Gate
  {i == tc_spell_gate(q) : String}

law execute_after_committed:
  for +es: List<&2, Sp.Ev>
  {Sp.early(ef_run(es, Sp.w0())) == 0n : Nat}

law uncommitted_drop_inert:
  for +es: List<&2, Sp.Ev>
  for no: {Sp.commits(es) == False{} : Bool}
  {ef_run(es, Sp.w0()) == Sp.w0() : Sp.World}

law effect_once:
  for +es: List<&2, Sp.Ev>
  {Bool.or(Sp.safe_intent(ef_run(es, Sp.w0())), Nat.is_le(Sp.effects(ef_run(es, Sp.w0())), 1n)) == True{} : Bool}

law tool_call_gate_example:
  {[FTc.ffi("0,T1,1,"), FTc.ffi("0,T0,"), FTc.ffi("0,F1,0,"), FTc.ffi("1,T0,1,0,"), FTc.ffi("1,T0,1,1,"), FTc.ffi("1,T1,1,0,"), FTc.ffi("1,T0,0,"), FTc.ffi("2,TFT"), FTc.ffi("2,TTT"), FTc.ffi("2,TTF")] == ["0,", "2,", "1,", "3,", "4,", "4,", "4,", "5,", "4,", "6,"] : List<&2, String>} & {[FTc.ffi("2,TT"), FTc.ffi("0,T0,x"), FTc.ffi("3,T")] == [SCon{'E', SCon{' ', "tool_call: malformed gate"}}, SCon{'E', SCon{' ', "tool_call: malformed gate"}}, SCon{'E', SCon{' ', "tool_call: malformed gate"}}] : List<&2, String>}

law effect_example:
  {ef_run([Sp.Delta{}, Sp.Delta{}, Sp.Crash{}], Sp.w0()) == Sp.w0() : Sp.World} & {ef_run([Sp.Delta{}, Sp.Commit{}, Sp.Start{Tc.Offered{Tc.Unsafe{}}}, Sp.Crash{}, Sp.Start{Tc.Offered{Tc.Unsafe{}}}], Sp.w0()) == Sp.Wd{True{}, Sp.Settled{Some{Tc.Unsafe{}}}, False{}, 1n, 1n, 0n} : Sp.World} & {ef_run([Sp.Commit{}, Sp.Start{Tc.Offered{Tc.Safe{}}}, Sp.Crash{}, Sp.Start{Tc.Offered{Tc.Safe{}}}, Sp.Finish{}], Sp.w0()) == Sp.Wd{True{}, Sp.Settled{Some{Tc.Safe{}}}, False{}, 2n, 1n, 0n} : Sp.World} & {ef_run([Sp.Commit{}, Sp.Abort{True{}}], Sp.w0()) == Sp.Wd{True{}, Sp.Settled{None{}}, False{}, 0n, 1n, 0n} : Sp.World}
