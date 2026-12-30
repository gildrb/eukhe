import Base
import ../../laws/infer.bend as Infer
import ./core_infer_answers_spelled/spell.bend as IS

def Infer.core_infer_left_over_spelled(q, fits, c, t):
  IS.is.run(q, SCon{c, t}, fits)
