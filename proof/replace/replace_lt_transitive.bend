import Base
import ../../laws/replace.bend as Replace
import ./base.bend as LAReplace

def Replace.replace_lt_transitive(xs, ys, zs, below, then):
  LAReplace.pr.lt_trans(xs, ys, zs, below, then)
