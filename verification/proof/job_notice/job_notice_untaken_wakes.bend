import Base
import ../base/logic/logic.bend as Logic
import ../../bend/job_notice.bend as JN
import ../../laws/job_notice.bend as JobNotice
import ../../bend/ffi_job_notice.bend as FJn
import ./base.bend as LA

def JobNotice.job_notice_untaken_wakes(by, other):
  match by:
    case JN.NoStop{}:
      {==}
    case JN.AgentStop{}:
      Logic.absurd_true({FJn.ffi(JobNotice.sp_w_req(JN.AgentStop{}, False{}, "")) == JobNotice.sp_w_reply(JN.Wakes{}) : String}, other)
    case JN.UserStop{}:
      {==}
    case JN.InterruptStop{}:
      {==}
