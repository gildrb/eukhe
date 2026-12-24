import Base
import ../../bend/shape.bend as S
import ../../laws/shape/match.bend as Shape
import ../../laws/shape/search.bend as ShapeSearch
import ./base/earliest.bend as LE

def ShapeSearch.shape_first_earliest_none(shs, text, none):
  LE.sfe.none(shs, text, 0n, none)
