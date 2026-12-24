import Base
import ../../laws/once.bend as Once
import ./base/entry.bend as LE

def Once.once_step_is_spec(es, fits):
  LE.oe.model(es, Nil{}, fits)
