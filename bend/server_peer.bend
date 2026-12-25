import Base

type Served is Data:
  Served{}
  OtherUid{}
  NoRecord{}
  OtherPid{}

def served.pid(same: Bool) -> Served:
  match same:
    case True{}:
      Served{}
    case False{}:
      OtherPid{}

def served.rec(+pid: Nat, rec: Nat) -> Served:
  match rec:
    case 0n:
      NoRecord{}
    case 1n+q:
      served.pid(Nat.is_eq(pid, 1n+q))

def served.uid(same: Bool, +pid: Nat, rec: Nat) -> Served:
  match same:
    case True{}:
      served.rec(pid, rec)
    case False{}:
      OtherUid{}

def served(+p: Nat, +own: Nat, +pid: Nat, rec: Nat) -> Served:
  served.uid(Nat.is_eq(p, own), pid, rec)
