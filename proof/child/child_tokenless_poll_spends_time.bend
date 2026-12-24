import Base
import ../../laws/child/model.bend as Child
import ./base.bend as LA

def Child.child_tokenless_poll_spends_time(s, f, tok, l, n, e):
  LA.pc.spends(l, e, tok, f)
