import Base
import ../../bend/text_pat.bend as Tp
import ../../laws/base.bend as LawsBase
import ../../laws/text_pat.bend as TextPat
import ./base.bend as LA
import ./text_pat_prefix_complete.bend as PTextPatPrefixComplete

def TextPat.text_pat_search_complete(a, u, b, its, h):
  LA.tpb.oc(a, u, b, its, TextPat.text_pat_prefix_complete(u, its, b, h))
