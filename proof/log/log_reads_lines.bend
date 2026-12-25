import Base
import ../../spec/durable/log.bend as Lg
import ../../laws/log.bend as Log
import ./base.bend as LA

def pl.parse_data(t: List<&2, Nat>) -> {Lg.P{Nil{}, t} == Lg.parse(Lg.data(t)) : Lg.P}:
  match t:
    case Nil{}:
      {==}
    case +x <> rest:
      %pl.parse_data(rest) : {Lg.P{Nil{}, x <> rest} == Lg.byte(1n+x, _) : Lg.P}
      {==}

def pl.reads_lines(+ls: List<&2, List<&2, Nat>>, +t: List<&2, Nat>) -> {Lg.recover(List.append(&2, Nat, Lg.render(ls), Lg.data(t))) == ls : List<&2, List<&2, Nat>>}:
  %LA.pl.recover_render(ls, Lg.data(t)) : {_ == ls : List<&2, List<&2, Nat>>}
  %pl.parse_data(t) : {List.append(&2, List<&2, Nat>, ls, Lg.P.ls(_)) == ls : List<&2, List<&2, Nat>>}
  %LA.pl.app_nil(List<&2, Nat>, ls) : {_ == ls : List<&2, List<&2, Nat>>}
  {==}

def Log.log_reads_lines(ls, t):
  pl.reads_lines(ls, t)
