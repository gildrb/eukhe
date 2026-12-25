import Base
import ../../bend/text_pat.bend as Tp
import ../../bend/overflow.bend as O
import ../../bend/ffi_overflow.bend as FO
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../../laws/text_pat.bend as TextPat
import ../../laws/overflow.bend as Overflow
import ./overflow_entry_reads.bend as POverflowEntryReads

def ova.reply(q: FO.Req) -> {FO.answer(q) == Overflow.sp_w_reply(q) : String}:
  match q:
    case FO.QOverflow{st, m, p, w, i, c, o}:
      {==}
    case FO.QRecoverable{st, d, o}:
      {==}

def Overflow.overflow_entry_answers(q, h):
  %Equal.sym(Wr.Dec<FO.Req>, FO.get_req(Overflow.sp_w_req(q, "")), Wr.Got{q, ""}, Overflow.overflow_entry_reads(q, "", h)) : {FO.ffi.got(_) == Overflow.sp_w_reply(q) : String}
  ova.reply(q)
