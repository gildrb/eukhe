import Base
import ../../laws/ai_text.bend as AiText
import ./base/api.bend as LP

def AiText.ai_api_sound(s, h):
  LP.aita.go_sound(s, True{}, h)
