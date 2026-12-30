import Base
import ../../laws/command/whole.bend as CommandWhole
import ./base/whole.bend as LACommandWhole

def CommandWhole.command_resolve_spec(t, line):
  LACommandWhole.pwh.resolve(t, line)
