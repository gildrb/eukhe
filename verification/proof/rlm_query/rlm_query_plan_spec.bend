import Base
import ../../bend/rlm_query.bend as Rq
import ../../spec/rlm/query.bend as QSpec
import ../../laws/rlm_query.bend as RlmQuery
import ./base/nat.bend as LN
import ./base/plan.bend as LP

def RlmQuery.rlm_query_plan_spec(r, c, w, b, u, sizes):
  LP.qp.plan(r, c, w, b, u, sizes)
