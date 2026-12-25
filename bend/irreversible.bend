import Base

def reversible.at(c: Nat) -> Bool:
  Nat.is_lt(c, 3n)

def irreversible(cs: List<&2, Nat>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> rest:
      Bool.or(Bool.not(reversible.at(c)), irreversible(rest))

type Entry is Data:
  Entry{key: Nat, run: Nat}

type Recorded is Data:
  New{n: Nat}
  Known{n: Nat}

def key.at(+es: List<&2, Entry>, +k: Nat) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Entry{j, r}:
          Nat.is_eq(j, k)

def find.go(es: List<&2, Entry>, +k: Nat, at: Nat, hit: Bool) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      None{}
    case e <> +rest:
      match hit:
        case True{}:
          Some{1n+at}
        case False{}:
          find.go(rest, k, 1n+at, key.at(rest, k))

def find(+es: List<&2, Entry>, +k: Nat, at: Nat) -> Maybe<&2, Nat>:
  find.go(es, k, at, key.at(es, k))

def record.of(m: Maybe<&2, Nat>, +es: List<&2, Entry>) -> Recorded:
  match m:
    case None{}:
      New{1n+List.length(&2, Entry, es)}
    case Some{n}:
      Known{n}

def record(+es: List<&2, Entry>, +k: Nat) -> Recorded:
  record.of(find(es, k, 0n), es)

def keep.of(m: Maybe<&2, Nat>, es: List<&2, Entry>, +k: Nat, +r: Nat) -> List<&2, Entry>:
  match m:
    case None{}:
      List.append(&2, Entry, es, [Entry{k, r}])
    case Some{n}:
      es

def keep(+es: List<&2, Entry>, +k: Nat, +r: Nat) -> List<&2, Entry>:
  keep.of(find(es, k, 0n), es, k, r)

def report.add(hit: Bool, n: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match hit:
    case True{}:
      n <> rest
    case False{}:
      rest

def report.go(es: List<&2, Entry>, +r: Nat, +at: Nat) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Entry{k, q}:
          report.add(Nat.is_eq(q, r), 1n+at, report.go(rest, r, 1n+at))

def report(es: List<&2, Entry>, +r: Nat) -> List<&2, Nat>:
  report.go(es, r, 0n)

def history(ops: List<&2, Entry>, es: List<&2, Entry>) -> List<&2, Entry>:
  match ops:
    case Nil{}:
      es
    case op <> rest:
      match op:
        case Entry{+k, +r}:
          history(rest, keep(es, k, r))
