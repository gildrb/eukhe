import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA

def TextPat.text_pat_prefix_sound(s, its, h):
  %h : LA.tpb.SP(s, its, _)
  LA.tpb.sp(s, its)
