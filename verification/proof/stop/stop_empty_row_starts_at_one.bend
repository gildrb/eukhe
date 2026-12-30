import Base
import ../base/logic/logic.bend as Logic
import ../../bend/run/recovery.bend as RnRecovery
import ./base/recover.bend as LR
import ../../laws/stop/recover.bend as StopRecover

def StopRecover.stop_empty_row_starts_at_one(rc, k, row, same, last, other):
  match k:
    case RnRecovery.Free{}:
      {==}
    case RnRecovery.Longs{}:
      {==}
    case RnRecovery.Leaks{}:
      {==}
    case RnRecovery.Loops{}:
      {==}
    case RnRecovery.Empties{}:
      Logic.absurd_true({RnRecovery.Rec.step(rc, RnRecovery.Empty{}, RnRecovery.Rec{RnRecovery.Empties{}, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Empties{}, 1n, same, last}} : RnRecovery.Dec}, other)
