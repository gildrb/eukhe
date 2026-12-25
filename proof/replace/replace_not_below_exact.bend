import Base
import ../../bend/replace.bend as Rp
import ../../laws/replace.bend as Replace
import ./base.bend as LA

def Replace.replace_not_below_exact(seen, b):
  LA.st.not_below_exact(b, seen)
