import Base
import ../../laws/doc_publish.bend as DocPublish
import ../../spec/harness/doc_publish.bend as S
import ./base.bend as LA

def DocPublish.doc_publish_refuses_gone(n, b, c, r, ls):
  LA.dpb.done(ls, 1n+n, S.Refused{})
