import Base
import ../../bend/run/decision.bend as RnDecision
import ../../bend/run/state.bend as RnState
import ../../laws/run/model.bend as Run
import ./base.bend as LA

def Run.run_message_reply(text, l, t):
  ({==}, {==}, LA.rk.note_budget(l, t, False{}))
