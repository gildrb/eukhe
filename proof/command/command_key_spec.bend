import Base
import ../../laws/command/whole.bend as CommandWhole
import ./base/whole.bend as LACommandWhole

def CommandWhole.command_key_spec(t, line, sel, k):
  LACommandWhole.pwh.key(t, line, sel, k)
