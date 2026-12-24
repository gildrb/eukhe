import Base
import ../../bend/launcher.bend as La
import ../../laws/launcher.bend as Launcher
import ./base.bend as LLa

def Launcher.launcher_quiesce_closes_idle(ws, a, i, c, at):
  LLa.la.at_here(~La.quiesce, i, ws, La.Wk{False{}, c}, at)
