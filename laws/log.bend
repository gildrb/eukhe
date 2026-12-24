import Base
import ../spec/durable/log.bend as Lg
import ../bend/log.bend as Lr
import ../bend/wire.bend as Wr
import ../bend/ffi_log.bend as FLg
import ./base.bend as LawsBase

law log_reads_lines:
  for +ls: List<&2, List<&2, Nat>>
  for +t: List<&2, Nat>
  {Lg.recover(List.append(&2, Nat, Lg.render(ls), Lg.data(t))) == ls : List<&2, List<&2, Nat>>}

law log_ack_durable:
  for d: Lg.Disk
  for e: Lg.Epoch
  exs rest: List<&2, List<&2, Nat>>
  {Lg.Disk.log(Lg.after(d, e)) == List.append(&2, List<&2, Nat>, List.append(&2, List<&2, Nat>, Lg.Disk.log(d), Lg.acked(d, e)), rest) : List<&2, List<&2, Nat>>}

law log_only_commits:
  for d: Lg.Disk
  for e: Lg.Epoch
  exs n: Nat
  {Lg.Disk.log(Lg.after(d, e)) == List.append(&2, List<&2, Nat>, Lg.Disk.log(d), List.take(&2, List<&2, Nat>, Lg.Epoch.cs(e), n)) : List<&2, List<&2, Nat>>}

def log_last.at(b: Nat, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case 0n:
      match m:
        case None{}:
          Some{0n}
        case Some{i}:
          Some{1n+i}
    case 1n+c:
      match m:
        case None{}:
          None{}
        case Some{i}:
          Some{1n+i}

def log_last(f: List<&2, Nat>) -> Maybe<&2, Nat>:
  match f:
    case Nil{}:
      None{}
    case b <> rest:
      log_last.at(b, log_last(rest))

def log_tail_spec.of(ls: List<&2, List<&2, Nat>>, t: List<&2, Nat>) -> Lr.Tail:
  match t:
    case Nil{}:
      Lr.Whole{}
    case x <> rest:
      Lr.Torn{List.length(&2, Nat, Lg.render(ls))}

def log_tail_spec.p(p: Lg.P) -> Lr.Tail:
  match p:
    case Lg.P{ls, t}:
      log_tail_spec.of(ls, t)

def log_tail_spec(f: List<&2, Nat>) -> Lr.Tail:
  log_tail_spec.p(Lg.parse(f))

def log_kept(t: Lr.Tail, f: List<&2, Nat>) -> Maybe<&2, List<&2, Nat>>:
  match t:
    case Lr.Whole{}:
      Some{f}
    case Lr.Torn{to}:
      Some{List.take(&2, Nat, f, to)}
    case Lr.Odd{}:
      None{}

law log_open_cuts_the_torn_tail:
  for +f: List<&2, Nat>
  {Lr.tail(List.length(&2, Nat, f), log_last(f)) == log_tail_spec(f) : Lr.Tail}

law log_open_keeps_the_complete_lines:
  for +f: List<&2, Nat>
  {log_kept(Lr.tail(List.length(&2, Nat, f), log_last(f)), f) == Some{Lg.render(Lg.recover(f))} : Maybe<&2, List<&2, Nat>>}

law log_open_refuses_odd_facts:
  for +len: Nat
  for +i: Nat
  for past: {Nat.is_lt(i, len) == False{} : Bool}
  {Lr.tail(len, Some{i}) == Lr.Odd{} : Lr.Tail}

type LogDo is Data:
  LogDo{a: Lr.Act, c: List<&2, Nat>}

def log_st(p: Lr.Plan) -> Lr.Store:
  match p:
    case Lr.Plan{s, acts}:
      s

def log_acts(p: Lr.Plan) -> List<&2, Lr.Act>:
  match p:
    case Lr.Plan{s, acts}:
      acts

def log_tag(acts: List<&2, Lr.Act>, +c: List<&2, Nat>, rest: List<&2, LogDo>) -> List<&2, LogDo>:
  match acts:
    case Nil{}:
      rest
    case a <> more:
      LogDo{a, c} <> log_tag(more, c, rest)

def log_plan(cs: List<&2, List<&2, Nat>>, s: Lr.Store) -> List<&2, LogDo>:
  match cs:
    case Nil{}:
      Nil{}
    case +c <> rest:
      +p = Lr.Store.commit(s, Nil{})
      log_tag(log_acts(p), c, log_plan(rest, log_st(p)))

def log_epoch_plan(cs: List<&2, List<&2, Nat>>) -> List<&2, LogDo>:
  +o = Lr.Store.open(True{})
  log_tag(log_acts(o), Nil{}, log_plan(cs, log_st(o)))

def log_exec(xs: List<&2, LogDo>, p: Nat, s: Lg.St) -> Lg.St:
  match xs:
    case Nil{}:
      s
    case x <> rest:
      match x:
        case LogDo{a, +c}:
          match a:
            case Lr.Ack{}:
              log_exec(rest, p, Lg.ack(c, s))
            case Lr.FlushParent{}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, Lg.parent(s))
            case Lr.AppendSide{i}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, s)
            case Lr.FlushSide{i}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, s)
            case Lr.FlushDir{}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, Lg.dir(s))
            case Lr.AppendMain{}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, Lg.append(c, s))
            case Lr.FlushMain{}:
              match p:
                case 0n:
                  s
                case 1n+q:
                  log_exec(rest, q, Lg.flush(s))

def log_after(d: Lg.Disk, e: Lg.Epoch) -> Lg.Disk:
  match e:
    case Lg.Epoch{cs, p, k, drop}:
      Lg.crash(k, drop, log_exec(log_epoch_plan(cs), p, Lg.open(d)))

def log_acked(d: Lg.Disk, e: Lg.Epoch) -> List<&2, List<&2, Nat>>:
  match e:
    case Lg.Epoch{cs, p, k, drop}:
      Lg.St.acked(log_exec(log_epoch_plan(cs), p, Lg.open(d)))

law log_plan_runs_the_model:
  for d: Lg.Disk
  for cs: List<&2, List<&2, Nat>>
  for p: Nat
  {log_exec(log_epoch_plan(cs), p, Lg.open(d)) == Lg.run(d, cs, p) : Lg.St}

law log_plan_ack_durable:
  for +d: Lg.Disk
  for e: Lg.Epoch
  exs rest: List<&2, List<&2, Nat>>
  {Lg.Disk.log(log_after(d, e)) == List.append(&2, List<&2, Nat>, List.append(&2, List<&2, Nat>, Lg.Disk.log(d), log_acked(d, e)), rest) : List<&2, List<&2, Nat>>}

law log_plan_only_commits:
  for +d: Lg.Disk
  for e: Lg.Epoch
  exs n: Nat
  {Lg.Disk.log(log_after(d, e)) == List.append(&2, List<&2, Nat>, Lg.Disk.log(d), List.take(&2, List<&2, Nat>, Lg.Epoch.cs(e), n)) : List<&2, List<&2, Nat>>}

def log_ixs(ds: List<&2, Bool>, +i: Nat) -> List<&2, Nat>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> more:
      i <> log_ixs(more, 1n+i)

def log_appends(ns: List<&2, Nat>) -> List<&2, Lr.Act>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> more:
      Lr.AppendSide{n} <> log_appends(more)

def log_flushes(ns: List<&2, Nat>) -> List<&2, Lr.Act>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> more:
      Lr.FlushSide{n} <> log_flushes(more)

def log_dir(need: Bool) -> List<&2, Lr.Act>:
  match need:
    case True{}:
      [Lr.FlushDir{}]
    case False{}:
      Nil{}

def log_fresh(ds: List<&2, Bool>) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> more:
      Bool.or(Bool.not(d), log_fresh(more))

def log_commit_spec(fsync: Bool, main: Bool, +ds: List<&2, Bool>) -> Lr.Plan:
  match fsync:
    case False{}:
      Lr.Plan{Lr.Store{False{}, main}, List.append(&2, Lr.Act, log_appends(log_ixs(ds, 0n)), [Lr.AppendMain{}, Lr.Ack{}])}
    case True{}:
      Lr.Plan{Lr.Store{True{}, True{}}, List.append(&2, Lr.Act, log_appends(log_ixs(ds, 0n)), List.append(&2, Lr.Act, log_flushes(log_ixs(ds, 0n)), List.append(&2, Lr.Act, log_dir(log_fresh(ds)), List.append(&2, Lr.Act, [Lr.AppendMain{}, Lr.FlushMain{}], List.append(&2, Lr.Act, log_dir(Bool.not(main)), [Lr.Ack{}])))))}

def log_is_flush(a: Lr.Act) -> Bool:
  match a:
    case Lr.FlushParent{}:
      True{}
    case Lr.AppendSide{i}:
      False{}
    case Lr.FlushSide{i}:
      True{}
    case Lr.FlushDir{}:
      True{}
    case Lr.AppendMain{}:
      False{}
    case Lr.FlushMain{}:
      True{}
    case Lr.Ack{}:
      False{}

def log_any_flush(acts: List<&2, Lr.Act>) -> Bool:
  match acts:
    case Nil{}:
      False{}
    case a <> more:
      Bool.or(log_is_flush(a), log_any_flush(more))

def log_session_flushes(dss: List<&2, List<&2, Bool>>, s: Lr.Store) -> Bool:
  match dss:
    case Nil{}:
      False{}
    case ds <> rest:
      +p = Lr.Store.commit(s, ds)
      Bool.or(log_any_flush(log_acts(p)), log_session_flushes(rest, log_st(p)))

law log_commit_plan:
  for fsync: Bool
  for main: Bool
  for +ds: List<&2, Bool>
  {Lr.Store.commit(Lr.Store{fsync, main}, ds) == log_commit_spec(fsync, main, ds) : Lr.Plan}

law log_open_storage:
  for fsync: Bool
  {log_st(Lr.Store.open(fsync)) == Lr.Store{fsync, False{}} : Lr.Store}

law log_without_fsync_never_flushes:
  for dss: List<&2, List<&2, Bool>>
  {Bool.or(log_any_flush(log_acts(Lr.Store.open(False{}))), log_session_flushes(dss, log_st(Lr.Store.open(False{})))) == False{} : Bool}

def log_spell_last(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))

def log_spell_req(len: Nat, last: Maybe<&2, Nat>) -> String:
  Wr.put_nat(len, log_spell_last(last, ""))

def log_spell_tail(t: Lr.Tail) -> String:
  match t:
    case Lr.Whole{}:
      Wr.put_nat(0n, "")
    case Lr.Torn{to}:
      Wr.put_nat(1n, Wr.put_nat(to, ""))
    case Lr.Odd{}:
      Wr.put_nat(2n, "")

def log_spell_act(a: Lr.Act, rest: String) -> String:
  match a:
    case Lr.FlushParent{}:
      Wr.put_nat(0n, rest)
    case Lr.AppendSide{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))
    case Lr.FlushSide{i}:
      Wr.put_nat(2n, Wr.put_nat(i, rest))
    case Lr.FlushDir{}:
      Wr.put_nat(3n, rest)
    case Lr.AppendMain{}:
      Wr.put_nat(4n, rest)
    case Lr.FlushMain{}:
      Wr.put_nat(5n, rest)
    case Lr.Ack{}:
      Wr.put_nat(6n, rest)

def log_answer(p: Lr.Plan) -> FLg.St & String:
  match p:
    case Lr.Plan{s, acts}:
      (FLg.Running{s}, Wr.put_list(~Lr.Act, ~log_spell_act, acts, ""))

def log_spell_sides(ds: List<&2, Bool>) -> String:
  Wr.put_list(~Bool, ~Wr.put_bool, ds, "")

def log_reply(r: FLg.St & String) -> String:
  (st, s) = r
  s

def log_state(r: FLg.St & String) -> FLg.St:
  (st, s) = r
  st

def log_replies(+evs: List<&2, String>, +st: FLg.St) -> List<&2, String>:
  match evs:
    case Nil{}:
      Nil{}
    case e <> t:
      log_reply(FLg.step(st, e)) <> log_replies(t, log_state(FLg.step(st, e)))

def log_fed_state(evs: List<&2, String>, st: FLg.St) -> FLg.St:
  match evs:
    case Nil{}:
      st
    case e <> t:
      log_fed_state(t, log_state(FLg.step(st, e)))

def log_refused(evs: List<&2, String>) -> List<&2, String>:
  match evs:
    case Nil{}:
      Nil{}
    case e <> t:
      Wr.err("log: the open was refused") <> log_refused(t)

def log_last_fits(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{i}:
      LawsBase.wire_fits(i)

law log_ffi_answers_the_open:
  for +len: Nat
  for +last: Maybe<&2, Nat>
  for fits: {Bool.and(LawsBase.wire_fits(len), log_last_fits(last)) == True{} : Bool}
  {FLg.ffi(log_spell_req(len, last)) == log_spell_tail(Lr.tail(len, last)) : String}

law log_ffi_reads_only_fitting_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FLg.ffi(s)) == False{} : Bool}
  exs len: Nat
  exs last: Maybe<&2, Nat>
  {s == log_spell_req(len, last) : String} & {Bool.and(LawsBase.wire_fits(len), log_last_fits(last)) == True{} : Bool}

law log_stepper_open:
  for fsync: Bool
  {FLg.open(Wr.put_bool(fsync, "")) == log_answer(Lr.Store.open(fsync)) : FLg.St & String}

law log_stepper_open_reads_only_a_bool:
  for +s: String
  for ok: {LawsBase.wire_opens_err(log_reply(FLg.open(s))) == False{} : Bool}
  exs fsync: Bool
  {s == Wr.put_bool(fsync, "") : String}

law log_stepper_open_refused_shuts:
  for +s: String
  for no: {LawsBase.wire_opens_err(log_reply(FLg.open(s))) == True{} : Bool}
  {log_state(FLg.open(s)) == FLg.Shut{} : FLg.St}

law log_stepper_commit:
  for +s: Lr.Store
  for +ds: List<&2, Bool>
  for fits: {LawsBase.wire_fits(List.length(&2, Bool, ds)) == True{} : Bool}
  {FLg.step(FLg.Running{s}, log_spell_sides(ds)) == log_answer(Lr.Store.commit(s, ds)) : FLg.St & String}

law log_stepper_reads_only_fitting_commits:
  for +st: FLg.St
  for +s: String
  for ok: {LawsBase.wire_opens_err(log_reply(FLg.step(st, s))) == False{} : Bool}
  exs ds: List<&2, Bool>
  {s == log_spell_sides(ds) : String} & {LawsBase.wire_fits(List.length(&2, Bool, ds)) == True{} : Bool}

law log_stepper_refusal_keeps_the_state:
  for +st: FLg.St
  for +s: String
  for no: {LawsBase.wire_opens_err(log_reply(FLg.step(st, s))) == True{} : Bool}
  {log_state(FLg.step(st, s)) == st : FLg.St}

law log_stepper_shut_refuses:
  for +s: String
  {LawsBase.wire_opens_err(log_reply(FLg.step(FLg.Shut{}, s))) == True{} : Bool}

def log_spell_req_then(len: Nat, last: Maybe<&2, Nat>, rest: String) -> String:
  Wr.put_nat(len, log_spell_last(last, rest))

law log_ffi_left_over_spelled:
  for +len: Nat
  for +last: Maybe<&2, Nat>
  for fits: {Bool.and(LawsBase.wire_fits(len), log_last_fits(last)) == True{} : Bool}
  for +c: Char
  for +t: String
  {FLg.ffi(log_spell_req_then(len, last, SCon{c, t})) == Wr.err("log: input left over") : String}

law log_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FLg.ffi(s), Wr.err("log: malformed request")) == False{} : Bool}
  exs len: Nat
  exs last: Maybe<&2, Nat>
  exs rest: String
  {(s, Bool.and(LawsBase.wire_fits(len), log_last_fits(last))) == (log_spell_req_then(len, last, rest), True{}) : String & Bool}

law log_stepper_open_left_over:
  for fsync: Bool
  for +c: Char
  for +t: String
  {log_reply(FLg.open(Wr.put_bool(fsync, SCon{c, t}))) == Wr.err("log: input left over") : String}

law log_stepper_open_malformed_unless_bool:
  for +s: String
  for other: {String.eq(log_reply(FLg.open(s)), Wr.err("log: malformed open")) == False{} : Bool}
  exs fsync: Bool
  exs rest: String
  {s == Wr.put_bool(fsync, rest) : String}

law log_stepper_left_over:
  for +st: Lr.Store
  for +ds: List<&2, Bool>
  for fits: {LawsBase.wire_fits(List.length(&2, Bool, ds)) == True{} : Bool}
  for +c: Char
  for +t: String
  {log_reply(FLg.step(FLg.Running{st}, Wr.put_list(~Bool, ~Wr.put_bool, ds, SCon{c, t}))) == Wr.err("log: input left over") : String}

law log_stepper_malformed_unless_commit:
  for +st: Lr.Store
  for +s: String
  for other: {String.eq(log_reply(FLg.step(FLg.Running{st}, s)), Wr.err("log: malformed commit")) == False{} : Bool}
  exs ds: List<&2, Bool>
  exs rest: String
  {(s, LawsBase.wire_fits(List.length(&2, Bool, ds))) == (Wr.put_list(~Bool, ~Wr.put_bool, ds, rest), True{}) : String & Bool}

law log_stepper_refused_open_history:
  for +s: String
  for no: {LawsBase.wire_opens_err(log_reply(FLg.open(s))) == True{} : Bool}
  for +evs: List<&2, String>
  {log_replies(evs, log_state(FLg.open(s))) == log_refused(evs) : List<&2, String>} & {log_fed_state(evs, log_state(FLg.open(s))) == FLg.Shut{} : FLg.St}

law log_fits_example:
  {Bool.and(Bool.and(LawsBase.wire_fits(10n), log_last_fits(Some{4n})), LawsBase.wire_fits(List.length(&2, Bool, [True{}, False{}]))) == True{} : Bool}

law log_ffi_example:
  {[FLg.ffi("10,1,4,"), FLg.ffi("10,1,9,"), FLg.ffi("0,0,"), FLg.ffi("7,0,"), FLg.ffi("3,1,5,"), FLg.ffi("1,2,"), FLg.ffi("0,0,x")] == ["1,5,", "0,", "0,", "1,0,", "2,", Wr.err("log: malformed request"), Wr.err("log: input left over")] : List<&2, String>}

law log_stepper_example:
  {[log_reply(FLg.open("T")), log_reply(FLg.open("F")), log_reply(FLg.step(FLg.Running{Lr.Store{True{}, False{}}}, "0,")), log_reply(FLg.step(FLg.Running{Lr.Store{True{}, True{}}}, "2,TF")), log_reply(FLg.step(FLg.Running{Lr.Store{False{}, False{}}}, "1,F")), log_reply(FLg.step(FLg.Running{Lr.Store{True{}, True{}}}, "1,X")), log_reply(FLg.open("X")), log_reply(FLg.step(FLg.Shut{}, "0,"))] == ["1,0,", "0,", "4,4,5,3,6,", "8,1,0,1,1,2,0,2,1,3,4,5,6,", "3,1,0,4,6,", Wr.err("log: malformed commit"), Wr.err("log: malformed open"), Wr.err("log: the open was refused")] : List<&2, String>}

def log_file(len: Nat, last: Maybe<&2, Nat>) -> List<&2, Nat>:
  match len:
    case 0n:
      Nil{}
    case 1n+k:
      match last:
        case None{}:
          1n <> log_file(k, None{})
        case Some{i}:
          match i:
            case 0n:
              0n <> log_file(k, None{})
            case 1n+j:
              1n <> log_file(k, Some{j})

def log_tail_facts.in(inside: Bool, len: Nat, i: Nat) -> Lr.Tail:
  match inside:
    case True{}:
      log_tail_spec(log_file(len, Some{i}))
    case False{}:
      Lr.Odd{}

def log_tail_facts(+len: Nat, last: Maybe<&2, Nat>) -> Lr.Tail:
  match last:
    case None{}:
      log_tail_spec(log_file(len, None{}))
    case Some{+i}:
      log_tail_facts.in(Nat.is_lt(i, len), len, i)

def log_rd_last.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Some{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def log_rd_last(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{None{}, s}
        case 1n:
          log_rd_last.some(Wr.get_nat(s))
        case 2n+k:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def log_ffi_spec.end(done: Bool, len: Nat, last: Maybe<&2, Nat>) -> String:
  match done:
    case True{}:
      log_spell_tail(log_tail_facts(len, last))
    case False{}:
      Wr.err("log: input left over")

def log_ffi_spec.last(len: Nat, r: Wr.Dec<Maybe<&2, Nat>>) -> String:
  match r:
    case Wr.Got{m, s}:
      log_ffi_spec.end(Wr.end(s), len, m)
    case Wr.Bad{}:
      Wr.err("log: malformed request")

def log_ffi_spec.len(r: Wr.Dec<Nat>) -> String:
  match r:
    case Wr.Got{n, s}:
      log_ffi_spec.last(n, log_rd_last(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.err("log: malformed request")

def log_ffi_spec(s: String) -> String:
  log_ffi_spec.len(Wr.get_nat(s))

def log_step_entry.commit(s: Lr.Store, ds: List<&2, Bool>) -> FLg.St & String:
  match s:
    case Lr.Store{fsync, main}:
      log_answer(log_commit_spec(fsync, main, ds))

def log_step_entry.end(done: Bool, s: Lr.Store, ds: List<&2, Bool>) -> FLg.St & String:
  match done:
    case True{}:
      log_step_entry.commit(s, ds)
    case False{}:
      (FLg.Running{s}, Wr.err("log: input left over"))

def log_step_entry.go(s: Lr.Store, r: Wr.Dec<List<&2, Bool>>) -> FLg.St & String:
  match r:
    case Wr.Got{ds, rest}:
      log_step_entry.end(Wr.end(rest), s, ds)
    case Wr.Bad{}:
      (FLg.Running{s}, Wr.err("log: malformed commit"))

def log_step_entry(st: FLg.St, s: String) -> FLg.St & String:
  match st:
    case FLg.Running{x}:
      log_step_entry.go(x, Wr.get_list(~Bool, ~Wr.get_bool, s))
    case FLg.Shut{}:
      (FLg.Shut{}, Wr.err("log: the open was refused"))

law log_tail_exact:
  for +len: Nat
  for +last: Maybe<&2, Nat>
  {Lr.tail(len, last) == log_tail_facts(len, last) : Lr.Tail}

law log_ffi_exact:
  for +s: String
  {FLg.ffi(s) == log_ffi_spec(s) : String}

law log_stepper_step_exact:
  for +st: FLg.St
  for +s: String
  {FLg.step(st, s) == log_step_entry(st, s) : FLg.St & String}
