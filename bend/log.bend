import Base

type Tail is Data:
  Whole{}
  Torn{to: Nat}
  Odd{}

def tail.at(same: Bool, to: Nat) -> Tail:
  match same:
    case True{}:
      Whole{}
    case False{}:
      Torn{to}

def tail.in(inside: Bool, +len: Nat, +to: Nat) -> Tail:
  match inside:
    case True{}:
      tail.at(Nat.is_eq(to, len), to)
    case False{}:
      Odd{}

def tail(+len: Nat, last: Maybe<&2, Nat>) -> Tail:
  match last:
    case None{}:
      tail.at(Nat.is_eq(0n, len), 0n)
    case Some{i}:
      +to = {1n+i : Nat}
      tail.in(Nat.is_le(to, len), len, to)

type Act is Data:
  FlushParent{}
  AppendSide{i: Nat}
  FlushSide{i: Nat}
  FlushDir{}
  AppendMain{}
  FlushMain{}
  Ack{}

type Store is Data:
  Store{fsync: Bool, main: Bool}

type Plan is Data:
  Plan{st: Store, acts: List<&2, Act>}

def plan.dir(need: Bool, rest: List<&2, Act>) -> List<&2, Act>:
  match need:
    case True{}:
      FlushDir{} <> rest
    case False{}:
      rest

def plan.appends(ds: List<&2, Bool>, +i: Nat, rest: List<&2, Act>) -> List<&2, Act>:
  match ds:
    case Nil{}:
      rest
    case d <> more:
      AppendSide{i} <> plan.appends(more, 1n+i, rest)

def plan.flushes(ds: List<&2, Bool>, +i: Nat, rest: List<&2, Act>) -> List<&2, Act>:
  match ds:
    case Nil{}:
      rest
    case d <> more:
      FlushSide{i} <> plan.flushes(more, 1n+i, rest)

def plan.fresh(ds: List<&2, Bool>) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> more:
      match d:
        case True{}:
          plan.fresh(more)
        case False{}:
          True{}

def Store.open(fsync: Bool) -> Plan:
  match fsync:
    case True{}:
      Plan{Store{True{}, False{}}, [FlushParent{}]}
    case False{}:
      Plan{Store{False{}, False{}}, Nil{}}

def Store.commit(s: Store, +ds: List<&2, Bool>) -> Plan:
  match s:
    case Store{fsync, main}:
      match fsync:
        case False{}:
          Plan{Store{False{}, main}, plan.appends(ds, 0n, [AppendMain{}, Ack{}])}
        case True{}:
          Plan{Store{True{}, True{}}, plan.appends(ds, 0n, plan.flushes(ds, 0n, plan.dir(plan.fresh(ds), AppendMain{} <> FlushMain{} <> plan.dir(Bool.not(main), [Ack{}]))))}
