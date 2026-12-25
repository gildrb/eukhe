import Base
import ../bend/shape.bend as S
import ../bend/image_marker_shapes.bend as IM

def sp_marker() -> S.Shape:
  S.Shape{S.Anywhere{}, [S.Lit{"[image #"}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{"]"}], False{}}

law image_marker_shapes_example:
  {[S.all(IM.marker(), "a [image #1] b [image #2] [image #1]"), S.all(IM.marker(), "[image #x] [image #1.5]"), S.all(IM.marker(), "[image #] [image #12 [Image #3]"), S.all(IM.marker(), "[[image #07]]")] == [[S.Fit{2n, 12n, [Some{"1"}]}, S.Fit{15n, 25n, [Some{"2"}]}, S.Fit{26n, 36n, [Some{"1"}]}], [], [], [S.Fit{1n, 12n, [Some{"07"}]}]] : List<&2, List<&2, S.Fit>>}
