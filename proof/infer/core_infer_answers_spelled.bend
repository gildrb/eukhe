import Base
import ../../bend/ffi_infer.bend as FIn
import ../../laws/infer.bend as Infer
import ./core_infer_answers_spelled/spell.bend as IS

def Infer.core_infer_answers_spelled(q, fits):
  Equal.trans(String, FIn.ffi(Infer.core_infer_spell_req(q, "")), FIn.answer(q), Infer.core_infer_spell_answer(q), IS.is.run(q, "", fits), IS.is.answer(q))
