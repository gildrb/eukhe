import Base
import ../bend/verify.bend as V
import ../bend/autonomous.bend as Au
import ../bend/ffi_autonomous.bend as FAu
import ../bend/work_left.bend as Wl
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/autonomous/autonomous.bend as SpA

law autonomous_continues_iff:
  for +f: Au.Facts
  {SpA.is_continue(Au.decide(f)) == SpA.continues(f) : Bool}

law autonomous_holds_iff:
  for +f: Au.Facts
  {SpA.is_hold(Au.decide(f)) == SpA.holds(f) : Bool}

law autonomous_off_iff:
  for +f: Au.Facts
  {SpA.is_off(Au.decide(f)) == SpA.off(f) : Bool}

law autonomous_claim_end_stops:
  for l: V.Label
  for b: Au.Budget
  for r: Wl.Reading
  for h: {SpA.claim_goes_on(Au.Facts{True{}, Au.Settled{}, Au.Ended{l}, b, r}) == False{} : Bool}
  {Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{l}, b, r}) == Au.Stop{Au.ByChecks{l}} : Au.Step}

law autonomous_asks_iff:
  for +f: Au.Facts
  {SpA.is_ask(Au.decide(f)) == SpA.asks(f) : Bool}

law autonomous_finishes_iff:
  for +f: Au.Facts
  {SpA.is_finish(Au.decide(f)) == SpA.finishes(f) : Bool}

law autonomous_short_stops:
  for +c: Au.Checks
  for r: Wl.Reading
  for h: {SpA.ended(c) == False{} : Bool}
  {Au.decide(Au.Facts{True{}, Au.Settled{}, c, Au.Short{}, r}) == Au.Stop{Au.ByBudget{}} : Au.Step}

law autonomous_example:
  {[Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Unchecked{}, Au.Working{}, Wl.Left{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Returned{}, Au.Working{}, Wl.Unread{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Failed{}}, Au.Working{}, Wl.Left{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Passed{}}, Au.Short{}, Wl.Left{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Unchecked{}, Au.Short{}, Wl.Unread{}}), Au.decide(Au.Facts{True{}, Au.Broken{}, Au.Unchecked{}, Au.Working{}, Wl.Unread{}}), Au.decide(Au.Facts{False{}, Au.Settled{}, Au.Ended{V.Passed{}}, Au.Working{}, Wl.Left{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Passed{}}, Au.Working{}, Wl.Unread{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Verified{}}, Au.Working{}, Wl.Left{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Passed{}}, Au.Working{}, Wl.Finished{}}), Au.decide(Au.Facts{True{}, Au.Settled{}, Au.Ended{V.Passed{}}, Au.Working{}, Wl.Unjudged{}})] == [Au.Continue{}, Au.Hold{}, Au.Stop{Au.ByChecks{V.Failed{}}}, Au.Stop{Au.ByChecks{V.Passed{}}}, Au.Stop{Au.ByBudget{}}, Au.Off{}, Au.Off{}, Au.Ask{}, Au.Finish{}, Au.Stop{Au.ByChecks{V.Passed{}}}, Au.Stop{Au.ByChecks{V.Passed{}}}] : List<&2, Au.Step>}

law autonomous_entry_answers:
  for +f: Au.Facts
  {FAu.ffi(SpA.w_req(f, "")) == SpA.w_step(Au.decide(f), "") : String}

law autonomous_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FAu.ffi(s)) == False{} : Bool}
  exs f: Au.Facts
  {s == SpA.w_req(f, "") : String}

law autonomous_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FAu.ffi(s)) == True{} : Bool}
  {FAu.ffi(s) == Wr.err("autonomous: malformed request") : String}

law autonomous_entry_left_over:
  for +f: Au.Facts
  for +ch: Char
  for +t: String
  {FAu.ffi(SpA.w_req(f, SCon{ch, t})) == Wr.err("autonomous: malformed request") : String}

law autonomous_entry_example:
  {[FAu.ffi("T0,0,0,0,"), FAu.ffi("T0,1,0,2,"), FAu.ffi("T0,2,3,1,2,"), FAu.ffi("T0,0,1,0,"), FAu.ffi("T1,0,0,0,"), FAu.ffi("F0,0,0,0,"), FAu.ffi("T0,2,3,0,0,"), FAu.ffi("T0,2,0,0,2,"), FAu.ffi("T0,2,3,0,1,"), FAu.ffi("T0,2,1,0,2,"), FAu.ffi("T2,0,0,0,"), FAu.ffi("T0,3,0,0,"), FAu.ffi("T0,2,4,0,0,"), FAu.ffi("T0,0,2,0,"), FAu.ffi("T0,0,0,4,"), FAu.ffi("X0,0,0,0,"), FAu.ffi("T0,0,0,"), FAu.ffi("T0,0,0,0,x")] == ["2,", "1,", "3,0,3,", "3,1,", "0,", "0,", "4,", "5,", "3,0,3,", "3,0,1,", Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request"), Wr.err("autonomous: malformed request")] : List<&2, String>}
