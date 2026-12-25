import Base
import ../../bend/ffi_err_text.bend as FE
import ../../laws/err_text.bend as ErrText
import ./base.bend as LA

def ErrText.err_text_entry_reads_only_requests(s, ok):
  LA.etb.top(s, FE.get_req(s), LA.etb.rp_all(s), ok)
