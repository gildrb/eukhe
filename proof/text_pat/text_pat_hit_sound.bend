import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA

def TextPat.text_pat_hit_sound(s, a, alts, h):
  %h : LA.tpb.HS(a, s, alts, _)
  LA.tpb.hs(a, s, alts)
