import Base
import ../../bend/phrase.bend as P
import ../../laws/phrase.bend as Phrase
import ./base.bend as LA

def Phrase.phrase_prefix_sound(s, its, end, h):
  %h : LA.phb.SP(s, its, end, _)
  LA.phb.sp(s, its, end)
