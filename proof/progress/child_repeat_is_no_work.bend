import Base
import ../../laws/progress.bend as Progress
import ./base.bend as LA

def Progress.child_repeat_is_no_work(seen, loop, within):
  LA.pp.repeat(seen, loop, within)
