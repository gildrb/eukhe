import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA

def TextPat.text_pat_prefix_complete(u, its, rest, h):
  %h : LA.tpb.CP(u, its, rest, _)
  LA.tpb.cp(u, its, rest)
