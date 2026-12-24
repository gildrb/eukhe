import Base
import ../../bend/phrase.bend as P
import ../../laws/phrase.bend as Phrase
import ./base.bend as LA

def Phrase.phrase_prefix_complete(u, its, rest, end, h, he):
  %h : LA.phb.CP(u, its, rest, end, _)
  LA.phb.cp(u, its, rest, end, he)
