import Base
import ../base/logic/logic.bend as Logic
import ../../bend/task_life.bend as Tl
import ../../spec/durable/task_life.bend as Sp

def tlb.IfSome(-A: Data, m: Maybe<&2, A>, G: Type) -> Type:
  match m:
    case None{}:
      Unit
    case Some{x}:
      G

def tlb.none_some(-A: Data, -x: A, -G: Type, e: {None{} == Some{x} : Maybe<&2, A>}) -> G:
  %e : tlb.IfSome(A, _, G)
  Unit{}

def tlb.some_none(-A: Data, -x: A, -G: Type, e: {Some{x} == None{} : Maybe<&2, A>}) -> G:
  tlb.none_some(A, x, G, Equal.sym(Maybe<&2, A>, Some{x}, None{}, e))

def tlb.IfZ(n: Nat, G: Type) -> Type:
  match n:
    case 0n:
      G
    case 1n+p:
      Unit

def tlb.succ_zero(-n: Nat, -G: Type, e: {1n+n == 0n : Nat}) -> G:
  %e : tlb.IfZ(_, G)
  Unit{}

def tlb.not_true(b: Bool, e: {Bool.not(b) == True{} : Bool}) -> {b == False{} : Bool}:
  match b:
    case True{}:
      Logic.absurd({True{} == False{} : Bool}, e)
    case False{}:
      {==}

def tlb.val(-A: Data, d: A, m: Maybe<&2, A>) -> A:
  match m:
    case None{}:
      d
    case Some{x}:
      x

def tlb.some_inj(-A: Data, +x: A, +y: A, e: {Some{x} == Some{y} : Maybe<&2, A>}) -> {x == y : A}:
  Equal.cong(Maybe<&2, A>, A, m => tlb.val(A, x, m), Some{x}, Some{y}, e)

def tlb.and_l(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      Logic.absurd({False{} == True{} : Bool}, h)

def tlb.and_r(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      Logic.absurd({b == True{} : Bool}, h)

def tlb.eq_true(a: Nat, b: Nat, h: {Nat.is_eq(a, b) == True{} : Bool}) -> {a == b : Nat}:
  match a b:
    case 0n 0n:
      {==}
    case 0n 1n+q:
      Logic.absurd({0n == 1n+q : Nat}, h)
    case 1n+p 0n:
      Logic.absurd({1n+p == 0n : Nat}, h)
    case 1n+p 1n+q:
      %tlb.eq_true(p, q, h) : {1n+p == 1n+_ : Nat}
      {==}
