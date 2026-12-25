import Base
import ../../bend/run/state.bend as RnState
import ../../bend/run/recovery.bend as RnRecovery
import ../../laws/run/recover.bend as RunRecover
import ./base.bend as LA

def RunRecover.rec_redo_retries_with_a_note(pass, l, t):
  LA.rk.note_budget(l, t, False{})
