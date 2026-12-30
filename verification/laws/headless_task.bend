import Base
import ../bend/headless_exit.bend as Hx
import ../bend/headless_task.bend as Ht
import ../bend/ffi_headless_task.bend as FHt
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/durable/headless_task.bend as SpT

law headless_task_incomplete_iff_unfinished:
  for +f: Ht.Facts
  {SpT.incomplete(Ht.decide(f)) == SpT.unfinished(f) : Bool}

law headless_task_unjudged_iff_unread:
  for +f: Ht.Facts
  {SpT.unjudged_task(Ht.decide(f)) == SpT.unjudged(f) : Bool}

law headless_task_asks_iff_unread:
  for +f: Ht.Facts
  {SpT.ask_task(Ht.decide(f)) == SpT.asks(f) : Bool}

law headless_task_unfinished_exits_one:
  for +f: Ht.Facts
  for h: {SpT.unfinished(f) == True{} : Bool}
  {Ht.decide(f) == Ht.Verdict{1n, Ht.Incomplete{}} : Ht.Verdict}

law headless_task_unjudged_exits_three:
  for +f: Ht.Facts
  for h: {SpT.unjudged(f) == True{} : Bool}
  {Ht.decide(f) == Ht.Verdict{3n, Ht.Unjudged{}} : Ht.Verdict}

law headless_task_asks_exits_three:
  for +f: Ht.Facts
  for h: {SpT.asks(f) == True{} : Bool}
  {Ht.decide(f) == Ht.Verdict{3n, Ht.Ask{}} : Ht.Verdict}

law headless_task_exit_stands:
  for +f: Ht.Facts
  for h: {SpT.unfinished(f) == False{} : Bool}
  for u: {SpT.unjudged(f) == False{} : Bool}
  for k: {SpT.asks(f) == False{} : Bool}
  {Ht.decide(f) == Ht.Verdict{Hx.code(SpT.cause_of(f)), Ht.Stands{}} : Ht.Verdict}

def exit_code(v: Hx.Verdict) -> Nat:
  match v:
    case Hx.Verdict{n, c}:
      n

def exit_cause(v: Hx.Verdict) -> Hx.Cause:
  match v:
    case Hx.Verdict{n, c}:
      c

law headless_task_stands_with_exit_code:
  for +g: Hx.Facts
  for +a: Bool
  for +r: Ht.Report
  for h: {SpT.unfinished(Ht.Facts{exit_cause(Hx.decide(g)), a, r}) == False{} : Bool}
  for u: {SpT.unjudged(Ht.Facts{exit_cause(Hx.decide(g)), a, r}) == False{} : Bool}
  for k: {SpT.asks(Ht.Facts{exit_cause(Hx.decide(g)), a, r}) == False{} : Bool}
  {SpT.code_of(Ht.decide(Ht.Facts{exit_cause(Hx.decide(g)), a, r})) == exit_code(Hx.decide(g)) : Nat}

law headless_task_zero_only_when_finished:
  for +f: Ht.Facts
  {Nat.is_eq(SpT.code_of(Ht.decide(f)), 0n) == Bool.and(Nat.is_eq(Hx.code(SpT.cause_of(f)), 0n), Bool.and(Bool.not(SpT.unfinished(f)), Bool.and(Bool.not(SpT.unjudged(f)), Bool.not(SpT.asks(f))))) : Bool}

law headless_task_example:
  {[Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RDone{}}), Ht.decide(Ht.Facts{Hx.CBudgetLimited{}, True{}, Ht.RUnasked{}}), Ht.decide(Ht.Facts{Hx.CBudgetLimited{}, True{}, Ht.RLeft{}}), Ht.decide(Ht.Facts{Hx.CRunFailed{Hx.ModelError{}}, True{}, Ht.RUnasked{}}), Ht.decide(Ht.Facts{Hx.CGaveUp{}, True{}, Ht.RUnasked{}}), Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RLeft{}}), Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RUnjudged{}}), Ht.decide(Ht.Facts{Hx.CAnswered{}, True{}, Ht.RUnasked{}}), Ht.decide(Ht.Facts{Hx.CAnswered{}, False{}, Ht.RUnasked{}}), Ht.decide(Ht.Facts{Hx.CAnswered{}, False{}, Ht.RLeft{}}), Ht.decide(Ht.Facts{Hx.CGaveUp{}, True{}, Ht.RUnjudged{}}), Ht.decide(Ht.Facts{Hx.CCommandFailed{}, False{}, Ht.RUnasked{}})] == [Ht.Verdict{0n, Ht.Stands{}}, Ht.Verdict{0n, Ht.Stands{}}, Ht.Verdict{0n, Ht.Stands{}}, Ht.Verdict{1n, Ht.Stands{}}, Ht.Verdict{1n, Ht.Stands{}}, Ht.Verdict{1n, Ht.Incomplete{}}, Ht.Verdict{3n, Ht.Unjudged{}}, Ht.Verdict{3n, Ht.Ask{}}, Ht.Verdict{0n, Ht.Stands{}}, Ht.Verdict{0n, Ht.Stands{}}, Ht.Verdict{1n, Ht.Stands{}}, Ht.Verdict{1n, Ht.Stands{}}] : List<&2, Ht.Verdict>}

law headless_task_entry_answers:
  for +f: Ht.Facts
  {FHt.ffi(SpT.w_task_req(f, "")) == SpT.w_verdict(Ht.decide(f), "") : String}

law headless_task_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FHt.ffi(s)) == False{} : Bool}
  exs f: Ht.Facts
  {s == SpT.w_task_req(f, "") : String}

law headless_task_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FHt.ffi(s)) == True{} : Bool}
  {FHt.ffi(s) == Wr.err("headless_task: malformed request") : String}

law headless_task_entry_left_over:
  for +f: Ht.Facts
  for +ch: Char
  for +t: String
  {FHt.ffi(SpT.w_task_req(f, SCon{ch, t})) == Wr.err("headless_task: malformed request") : String}

law headless_task_entry_example:
  {[FHt.ffi("0,T1,"), FHt.ffi("0,T0,"), FHt.ffi("0,F0,"), FHt.ffi("3,0,T0,"), FHt.ffi("9,T0,"), FHt.ffi("0,T2,"), FHt.ffi("0,T3,"), FHt.ffi("0,0,T0,"), FHt.ffi("11,T0,"), FHt.ffi("0,T4,"), FHt.ffi("0,X0,"), FHt.ffi("0,T"), FHt.ffi("0,T0,x")] == ["0,0,", "3,3,", "0,0,", "1,0,", "0,0,", "1,1,", "3,2,", Wr.err("headless_task: malformed request"), Wr.err("headless_task: malformed request"), Wr.err("headless_task: malformed request"), Wr.err("headless_task: malformed request"), Wr.err("headless_task: malformed request"), Wr.err("headless_task: malformed request")] : List<&2, String>}
