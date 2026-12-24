import Base
import ../../laws/tree.bend as Tree
import ./base/wire.bend as LAWire

def Tree.tree_ffi_ask_round_trip(q, rest, h):
  LAWire.tf.ask_rt(q, rest, h)
