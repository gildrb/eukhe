import Base
import ../../bend/path_policy.bend as Pp

def pp_cls_secret(c: Pp.Cls) -> Bool:
  match c:
    case Pp.Inside{}:
      False{}
    case Pp.Outside{}:
      False{}
    case Pp.Protected{}:
      False{}
    case Pp.Secret{}:
      True{}

def pp_read_effs(sec: Bool) -> List<&2, Nat>:
  match sec:
    case True{}:
      [0n, 6n]
    case False{}:
      [0n]

def pp_write_effs(c: Pp.Cls) -> List<&2, Nat>:
  match c:
    case Pp.Inside{}:
      [1n]
    case Pp.Outside{}:
      [1n, 4n]
    case Pp.Protected{}:
      [1n, 5n]
    case Pp.Secret{}:
      [1n, 6n]

def pp_effs(c: Pp.Cls, a: Pp.Acc) -> List<&2, Nat>:
  match a:
    case Pp.Rd{}:
      pp_read_effs(pp_cls_secret(c))
    case Pp.Ls{}:
      pp_read_effs(pp_cls_secret(c))
    case Pp.Sr{h}:
      pp_read_effs(Bool.or(h, pp_cls_secret(c)))
    case Pp.Wr{}:
      pp_write_effs(c)

law gate_effs_exact:
  for c: Pp.Cls
  for a: Pp.Acc
  {Pp.effs(c, a) == pp_effs(c, a) : List<&2, Nat>}
