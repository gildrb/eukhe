import Base
import ../../bend/child.bend as Ch
import ../../laws/child/model.bend as Child
import ./base.bend as LA

def Child.child_token_is_progress(cfg, tok, l, n, e, x):
  ({==}, LA.pc.spends(l, e, tok, Ch.Cfg.fails(cfg)))
