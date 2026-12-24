import Base
import ../../laws/ai_text.bend as AiText
import ./base/boundary.bend as LB

def AiText.ai_boundary_sound(s, i, l, h):
  LB.aitb.fin_law(s, i, l, LB.aitb.sound(s, i, l, h))
