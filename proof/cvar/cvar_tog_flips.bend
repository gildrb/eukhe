import Base
import ../../bend/cvar.bend as Cv
import ../../laws/cvar/resolution.bend as Cvar
import ./base/verdict.bend as LV

def Cvar.cvar_tog_flips(ds, cfg, fam, l, x, b, allowed, val):
  LV.tg.allowed(Cv.find(ds, x), l, ds, cfg, fam, x, Cv.VBool{b}, {==}, allowed, val)
