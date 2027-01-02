import Base
import ../../bend/attack.bend as At
import ../../bend/strength.bend as St
import ../../laws/attack.bend as Attack
import ./base/model.bend as LA

def Attack.attack_never_promotes(now, gs, os, uncertified):
  LA.am.blocked(Bool.not(At.survived(os)), St.certified(now, gs), uncertified)
