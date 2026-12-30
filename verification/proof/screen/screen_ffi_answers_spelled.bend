import Base
import ../../bend/ffi_screen.bend as FSc
import ../../bend/wire.bend as Wr
import ../../laws/screen/interface.bend as Screen
import ./screen_ffi_answers_spelled/spell.bend as SP

def Screen.screen_ffi_answers_spelled(q, fits):
  %Equal.sym(String, Screen.screen_spell_req(q, ""), FSc.put_req(q, ""), SP.scsp.req(q, "")) : {FSc.ffi(_) == Screen.screen_spell_answer(q) : String}
  %Equal.sym(Wr.Dec<FSc.Req>, FSc.get_req(FSc.put_req(q, "")), Wr.Got{q, ""}, SP.scsp.rt(q, "", fits)) : {FSc.ffi.of(_) == Screen.screen_spell_answer(q) : String}
  SP.scsp.answer(q)
