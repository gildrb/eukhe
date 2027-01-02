import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ../../bend/headless_task.bend as Ht
import ../../spec/verified/verify.bend as SV
import ../../spec/verified/strength.bend as S
import ../../spec/verified/attack.bend as SA
import ../../laws/attack.bend as Attack
import ../strength/base/model.bend as LS
import ./base/model.bend as LA

def Attack.attack_never_certifies_past_a_blocking_check(now, gs, os, blocked):
  LA.am.blocked(Bool.not(At.survived(os)), St.certified(now, gs), LA.am.blocked(St.shown(now, gs), St.clear(now, gs), blocked))
