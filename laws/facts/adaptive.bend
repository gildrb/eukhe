import Base
import ../../bend/ffi_model_facts.bend as FMF
import ../../bend/infer.bend as If
import ../../bend/wire.bend as Wr
import ../model_facts.bend as ModelFacts

law facts_adaptive_compat_wins:
  for +b: Bool
  for +a: If.Ans
  for +fits: {ModelFacts.mf.ans_fits(a) == True{} : Bool}
  {FMF.ffi(ModelFacts.spell_adaptive(Some{b}, a)) == Wr.put_bool(b, "") : String}

law facts_adaptive_else_flag:
  for +a: If.Ans
  for +fits: {ModelFacts.mf.ans_fits(a) == True{} : Bool}
  {FMF.ffi(ModelFacts.spell_adaptive(None{}, a)) == FMF.ffi(ModelFacts.spell_flag(a, False{})) : String}
