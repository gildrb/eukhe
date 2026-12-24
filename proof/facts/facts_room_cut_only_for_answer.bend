import Base
import ../../bend/facts.bend as Fx
import ../../laws/facts/model.bend as Facts
import ../base/logic/logic.bend as LLogicLogic
import ../base/nat.bend as LNat
import ./base.bend as LA

def Facts.facts_room_cut_only_for_answer(b, m, a, fits):
  LA.fr.cut(b, m, a, fits)
