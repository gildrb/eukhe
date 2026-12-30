import Base
import ../../bend/once.bend as O
import ../../spec/once/life.bend as S
import ../../laws/once.bend as Once
import ./base.bend as LA

def Once.once_life_step_is_spec(j, r):
  %Once.once_life_is_spec(j) : {O.life.step(_, r) == S.life_spec(List.append(&2, O.Rec, j, [r])) : O.Life}
  %Once.once_life_is_spec(List.append(&2, O.Rec, j, [r])) : {O.life.step(O.life(j), r) == _ : O.Life}
  Equal.sym(O.Life, O.life(List.append(&2, O.Rec, j, [r])), O.life.step(O.life(j), r), LA.ob.go_snoc(j, r))
