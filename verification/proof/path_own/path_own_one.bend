import Base
import ../../bend/path_own.bend as Po
import ../../laws/path_own.bend as PathOwn
import ./base.bend as LA

def PathOwn.path_own_one(r, at, c):
  LA.po.one(Po.names(r, at), c)
