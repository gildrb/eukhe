import Base
import ../../bend/ffi_orphan.bend as FO
import ../../laws/orphan.bend as Orphan
import ./base.bend as LA

def Orphan.orphan_ffi_answers_spelled(q, fits):
  Equal.trans(String, FO.ffi(Orphan.orphan_spell_req(q, "")), FO.put_reply(FO.decide(q), ""), Orphan.orphan_spell_answer(q), LA.oe.run(q, "", fits), LA.oe.answer(q))
