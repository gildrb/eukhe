import Base
import ../../bend/ffi_rlm_query.bend as FRq
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/rlm_query.bend as RlmQuery
import ./base/entry.bend as LE

def RlmQuery.rlm_query_entry_reads(s, ok):
  LE.re.top(s, FRq.get_req(s), LE.re.x.req(s), ok)
