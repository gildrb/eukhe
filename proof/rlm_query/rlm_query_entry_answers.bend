import Base
import ../../bend/ffi_rlm_query.bend as FRq
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/rlm_query.bend as RlmQuery
import ./base/entry.bend as LE

def RlmQuery.rlm_query_entry_answers(q, fit):
  %Equal.sym(Wr.Dec<FRq.Req>, FRq.get_req(RlmQuery.rq_w_req(q, "")), Wr.Got{q, ""}, LE.re.req_rt(q, "", fit)) : {FRq.ffi.got(_) == RlmQuery.rq_w_reply(q) : String}
  LE.re.reply(q)
