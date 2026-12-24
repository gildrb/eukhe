import Base
import ../base/logic/logic.bend as Logic
import ../../bend/run/recovery.bend as RnRecovery
import ./base/recover.bend as LR
import ../../laws/stop/recover.bend as StopRecover

def StopRecover.stop_think_row_starts_at_one(lg, lk, rd, rp, lower, k, row, same, last, other):
  match k:
    case RnRecovery.Free{}:
      {==}
    case RnRecovery.Longs{}:
      Logic.absurd_true({RnRecovery.Rec.step(RnRecovery.RCfg{1n+lg, lk, rd, rp}, RnRecovery.Think{False{}, lower}, RnRecovery.Rec{RnRecovery.Longs{}, row, same, last}) == RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{RnRecovery.Longs{}, 1n, same, last}} : RnRecovery.Dec}, other)
    case RnRecovery.Leaks{}:
      {==}
    case RnRecovery.Loops{}:
      {==}
    case RnRecovery.Empties{}:
      {==}
