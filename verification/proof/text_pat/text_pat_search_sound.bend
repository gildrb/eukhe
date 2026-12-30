import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA

def TextPat.text_pat_search_sound(s, its, h):
  %h : LA.tpb.OSP(s, its, _)
  LA.tpb.os(s, its)
