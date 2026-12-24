import Base
import ../../bend/phrase.bend as P
import ../../laws/phrase.bend as Phrase
import ./base.bend as LA
import ./phrase_prefix_complete.bend as PPhrasePrefixComplete

def Phrase.phrase_search_complete(a, u, b, st, its, en, h, hs, he):
  +e = Phrase.phrase_prefix_complete(u, its, b, en, h, he)
  +hm = Equal.trans(Bool, LA.phb.may_at(a, st, True{}), Phrase.sp_start_ok(st, a), True{}, LA.phb.start(st, a), hs)
  LA.phb.oc(a, String.append(u, b), st, its, en, True{}, hm, e)
