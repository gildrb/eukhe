import Base
import ../../laws/tree.bend as Tree
import ../base/retry.bend as LRetry
import ./base/tree/sound.bend as LATreeSound

def Tree.tree_apply_sound(t, LRetry.good, r):
  LATreeSound.apply_sound(t, LRetry.good, r)
