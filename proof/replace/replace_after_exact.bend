import Base
import ../../bend/replace.bend as Rp
import ../../laws/replace.bend as Replace
import ./base.bend as LA

def Replace.replace_after_exact(s, d):
  LA.st.after_exact(s, d)
