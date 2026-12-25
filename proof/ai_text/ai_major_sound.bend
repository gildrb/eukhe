import Base
import ../../bend/model_name.bend as M
import ../../laws/ai_text.bend as AiText
import ../model_name/base.bend as LA
import ./base/major.bend as LM

def AiText.ai_major_sound(id, d, h):
  LM.aitm.s1(id, d, M.strip("gemini-", id), LA.mnb.sp("gemini-", id), h)
