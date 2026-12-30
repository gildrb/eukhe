import Base
import ../base/logic/logic.bend as Logic
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/headless_task.bend as Ht
import ../../spec/verified/verify.bend as SV
import ../../spec/verified/strength.bend as S
import ../../laws/strength.bend as Strength
import ./base/model.bend as LS

def Strength.strength_record_needs_verifier(who, i, m, gs, no):
  match who:
    case V.Owner{}:
      {==}
    case V.Worker{}:
      {==}
    case V.Verifier{}:
      Logic.absurd_true({St.record(V.Verifier{}, i, m, gs) == (False{}, gs) : Bool & List<&2, St.Gauge>}, no)
