import Base
import ../../spec/durable/log.bend as Lg
import ../../bend/log.bend as Lr
import ../../laws/log.bend as Log
import ./base.bend as LA

def Log.log_open_cuts_the_torn_tail(f):
  %LA.pl.last_parse(f) : {Lr.tail(List.length(&2, Nat, f), _) == Log.log_tail_spec(f) : Lr.Tail}
  %LA.pl.len_parse(f) : {Lr.tail(_, LA.pl.lastof(Lg.P.ls(Lg.parse(f)))) == Log.log_tail_spec(f) : Lr.Tail}
  LA.pl.tail_p(Lg.parse(f))
