import Base
import ../../laws/command/whole.bend as CommandWhole
import ./base/whole.bend as LACommandWhole

def CommandWhole.command_menu_spec(t, line):
  LACommandWhole.pwh.menu(t, line)
