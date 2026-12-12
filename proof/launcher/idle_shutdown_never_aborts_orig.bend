# eukhe: the proof of LAW idle_shutdown_never_aborts

import Base
import ../../bend/launcher.bend as La
import ../../laws/launcher.bend as Launcher
import ./idle_shutdown_never_aborts.bend as Idle

def ps.project(s: La.St, h: {Launcher.la_aborted(s) == 0n : Nat}) -> {La.St.aborted(s) == 0n : Nat}:
  match s:
    case La.St{ws, a, d}:
      h

def Launcher.idle_shutdown_never_aborts_orig(bs, ops):
  ps.project(La.run(bs, ops), Idle.ps.idle_shutdown_never_aborts(bs, ops))
