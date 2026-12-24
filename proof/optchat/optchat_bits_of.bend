import Base
import ../../laws/optchat.bend as Optchat
import ./base/bits.bend as LAB

def Optchat.optchat_bits_of(n):
  (LAB.ob.val_of(n), LAB.ob.canon_of(n))
