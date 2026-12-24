import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA

def TextPat.text_pat_any_sound(s, ps, h):
  %h : LA.tpb.AS(s, ps, _)
  LA.tpb.asd(s, ps)
