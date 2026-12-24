import Base
import ../../bend/ffi_child.bend as FCh
import ../../laws/child/entry.bend as Child
import ./base.bend as LA

def Child.child_entry_answers_spelled(r, fits):
  Equal.trans(String, FCh.ffi(Child.ch_spell_req(r, "")), LA.lo.fin(r, True{}), Child.ch_spell_answer(r), LA.lo.run(r, "", fits), LA.lo.answer(r))
