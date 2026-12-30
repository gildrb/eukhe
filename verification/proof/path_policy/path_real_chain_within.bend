import Base
import ../../bend/path_policy.bend as Pp
import ../../bend/tools.bend as Tl
import ../../laws/path_policy/policy.bend as PathPolicy
import ./base.bend as LA
import ./base/lemmas.bend as LAE
import ./base/real.bend as Real

def pch.find_none(k: Nat) -> {Pp.link.find(PathPolicy.pp_chain(k), [0n]) == None{} : Maybe<&2, Pp.Link>}:
  match k:
    case 0n:
      {==}
    case 1n+j:
      pch.find_none(j)

def pch.fs_at(b: Bool, +k: Nat, +i: Nat, eb: {Nat.is_eq(k, i) == b : Bool}, le: {Nat.is_le(1n+i, 1n+k) == True{} : Bool}, ih: {Nat.is_le(1n+i, k) == True{} : Bool} -> {Pp.link.find(PathPolicy.pp_chain(k), [1n+i]) == Some{Pp.Link{[1n+i], True{}, [Tl.Name{i}]}} : Maybe<&2, Pp.Link>}) -> {Pp.link.pick(Bool.and(b, True{}), Pp.Link{[1n+k], True{}, [Tl.Name{k}]}, Pp.link.find(PathPolicy.pp_chain(k), [1n+i])) == Some{Pp.Link{[1n+i], True{}, [Tl.Name{i}]}} : Maybe<&2, Pp.Link>}:
  match b:
    case True{}:
      +e = LAE.pp.eq_true(k, i, eb)
      Equal.cong(Nat, Maybe<&2, Pp.Link>, z => Some{Pp.Link{[1n+z], True{}, [Tl.Name{z}]}}, k, i, e)
    case False{}:
      ih(Real.prw.le_ne(i, k, le, eb))

def pch.find_some(k: Nat, +i: Nat) -> {Nat.is_le(1n+i, k) == True{} : Bool} -> {Pp.link.find(PathPolicy.pp_chain(k), [1n+i]) == Some{Pp.Link{[1n+i], True{}, [Tl.Name{i}]}} : Maybe<&2, Pp.Link>}:
  match k:
    case 0n:
      h => LA.pp.absurdF({Pp.link.find(Nil{}, [1n+i]) == Some{Pp.Link{[1n+i], True{}, [Tl.Name{i}]}} : Maybe<&2, Pp.Link>}, h)
    case 1n++j:
      h => pch.fs_at(Nat.is_eq(j, i), j, i, {==}, h, pch.find_some(j, i))

def pch.walk(i: Nat, f: Nat, +K: Nat, +iK: {Nat.is_le(i, K) == True{} : Bool}, fi: {Nat.is_le(i, f) == True{} : Bool}) -> {Pp.go(f, [Tl.Name{i}], PathPolicy.pp_chain(K), Nil{}, False{}, Pp.link.find(PathPolicy.pp_chain(K), [i])) == Pp.Res{[0n], False{}} : Pp.Res}:
  match i:
    case 0n:
      match f:
        case 0n:
          %Equal.sym(Maybe<&2, Pp.Link>, Pp.link.find(PathPolicy.pp_chain(K), [0n]), None{}, pch.find_none(K)) : {Pp.go(0n, [Tl.Name{0n}], PathPolicy.pp_chain(K), Nil{}, False{}, _) == Pp.Res{[0n], False{}} : Pp.Res}
          {==}
        case 1n+g:
          %Equal.sym(Maybe<&2, Pp.Link>, Pp.link.find(PathPolicy.pp_chain(K), [0n]), None{}, pch.find_none(K)) : {Pp.go(1n+g, [Tl.Name{0n}], PathPolicy.pp_chain(K), Nil{}, False{}, _) == Pp.Res{[0n], False{}} : Pp.Res}
          {==}
    case 1n++a:
      match f:
        case 0n:
          LA.pp.absurdF({Pp.go(0n, [Tl.Name{1n+a}], PathPolicy.pp_chain(K), Nil{}, False{}, Pp.link.find(PathPolicy.pp_chain(K), [1n+a])) == Pp.Res{[0n], False{}} : Pp.Res}, fi)
        case 1n+g:
          +ea = Equal.sym(Maybe<&2, Pp.Link>, Pp.link.find(PathPolicy.pp_chain(K), [1n+a]), Some{Pp.Link{[1n+a], True{}, [Tl.Name{a}]}}, pch.find_some(K, a)(iK))
          %ea : {Pp.go(1n+g, [Tl.Name{1n+a}], PathPolicy.pp_chain(K), Nil{}, False{}, _) == Pp.Res{[0n], False{}} : Pp.Res}
          pch.walk(a, g, K, Real.prw.le_pred(a, K, iK), fi)

def PathPolicy.path_real_chain_within(k, le):
  pch.walk(k, 40n, k, Real.prw.le_refl(k), le)
