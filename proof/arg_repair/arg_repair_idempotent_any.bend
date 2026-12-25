import Base
import ../../bend/arg_repair.bend as Ar
import ../../laws/arg_repair.bend as ArgRepair
import ./arg_repair_idempotent.bend as PIdempotent

def ArgRepair.arg_repair_idempotent_any(sc, d, args, os, rs, ok):
  PIdempotent.id.all(sc, d, args, os, rs, ok)
