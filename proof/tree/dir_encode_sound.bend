import Base
import ../../laws/tree.bend as Tree
import ./base/director.bend as LADirector

def Tree.dir_encode_sound(s):
  LADirector.pd.dir_encode_sound(s)
