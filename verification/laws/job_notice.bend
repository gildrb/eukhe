import Base
import ../bend/job_notice.bend as JN
import ../bend/ffi_job_notice.bend as FJn
import ../bend/wire.bend as Wr
import ../spec/durable/job_notice.bend as S
import ./base.bend as LawsBase

def sp_tag(by: JN.Stopper) -> Nat:
  match by:
    case JN.NoStop{}:
      0n
    case JN.AgentStop{}:
      1n
    case JN.UserStop{}:
      2n
    case JN.InterruptStop{}:
      3n

def sp_w_req(by: JN.Stopper, taken: Bool, rest: String) -> String:
  Wr.put_nat(sp_tag(by), Wr.put_bool(taken, rest))

def sp_w_reply(n: JN.Notice) -> String:
  match n:
    case JN.Drops{}:
      Wr.put_nat(0n, "")
    case JN.Wakes{}:
      Wr.put_nat(1n, "")

law job_notice_agent_never_wakes:
  for taken: Bool
  {FJn.ffi(sp_w_req(JN.AgentStop{}, taken, "")) == sp_w_reply(JN.Drops{}) : String}

law job_notice_taken_never_wakes:
  for by: JN.Stopper
  {FJn.ffi(sp_w_req(by, True{}, "")) == sp_w_reply(JN.Drops{}) : String}

law job_notice_untaken_wakes:
  for by: JN.Stopper
  for other: {S.by_agent(by) == False{} : Bool}
  {FJn.ffi(sp_w_req(by, False{}, "")) == sp_w_reply(JN.Wakes{}) : String}

law job_notice_refines_spec:
  for by: JN.Stopper
  for taken: Bool
  {JN.notice(by, taken) == S.notice(by, taken) : JN.Notice}

law job_notice_entry_is_spec:
  for by: JN.Stopper
  for taken: Bool
  {FJn.ffi(sp_w_req(by, taken, "")) == sp_w_reply(S.notice(by, taken)) : String}

law job_notice_entry_reads:
  for by: JN.Stopper
  for taken: Bool
  for +rest: String
  {FJn.get_req(sp_w_req(by, taken, rest)) == Wr.Got{FJn.Req{by, taken}, rest} : Wr.Dec<FJn.Req>}

law job_notice_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FJn.ffi(s)) == False{} : Bool}
  exs by: JN.Stopper
  exs taken: Bool
  {s == sp_w_req(by, taken, "") : String}

law job_notice_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FJn.ffi(s)) == True{} : Bool}
  {FJn.ffi(s) == Wr.err("job_notice: malformed request") : String}

law job_notice_entry_example:
  {[FJn.ffi("0,F"), FJn.ffi("1,F"), FJn.ffi("2,F"), FJn.ffi("3,F"), FJn.ffi("0,T"), FJn.ffi("1,T"), FJn.ffi("2,T"), FJn.ffi("3,T")] == ["1,", "0,", "1,", "1,", "0,", "0,", "0,", "0,"] : List<&2, String>} &
  {[FJn.ffi("4,F"), FJn.ffi("1,"), FJn.ffi("1,FT"), FJn.ffi("01,F")] == [Wr.err("job_notice: malformed request"), Wr.err("job_notice: malformed request"), Wr.err("job_notice: malformed request"), Wr.err("job_notice: malformed request")] : List<&2, String>}
