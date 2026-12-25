import Base

type Saved is Data:
  NoDefault{}
  Default{m: Nat}

type Next is Data:
  NoNext{}
  Next{n: Nat}

type In is Data:
  In{saved: Saved, cat: Bool, key: Bool, out: Bool, next: Next}

type Reason is Data:
  NotInCatalog{}
  NoCredentials{}
  NotInScope{}

type Key is Data:
  K{m: Nat, r: Reason}

type Pick is Data:
  Saved{}
  Other{n: Nat}

type Sub is Data:
  Kept{}
  Swapped{k: Key}

type Res is Data:
  Runs{p: Pick, s: Sub}
  Nothing{}
  Refused{k: Key}

type Run is Data:
  On{p: Pick}
  Idle{}

type Session is Data:
  Session{run: Run, notes: List<&2, Key>}

def chain(next: Next) -> Res:
  match next:
    case NoNext{}:
      Nothing{}
    case Next{n}:
      Runs{Other{n}, Kept{}}

def swap(k: Key, next: Next) -> Res:
  match next:
    case NoNext{}:
      Refused{k}
    case Next{n}:
      Runs{Other{n}, Swapped{k}}

def scoped(+m: Nat, out: Bool, next: Next) -> Res:
  match out:
    case True{}:
      swap(K{m, NotInScope{}}, next)
    case False{}:
      Runs{Saved{}, Kept{}}

def keyed(+m: Nat, key: Bool, out: Bool, next: Next) -> Res:
  match key:
    case True{}:
      scoped(m, out, next)
    case False{}:
      Refused{K{m, NoCredentials{}}}

def listed_in(+m: Nat, cat: Bool, key: Bool, out: Bool, next: Next) -> Res:
  match cat:
    case True{}:
      keyed(m, key, out, next)
    case False{}:
      swap(K{m, NotInCatalog{}}, next)

def resolve(x: In) -> Res:
  match x:
    case In{saved, cat, key, out, next}:
      match saved:
        case NoDefault{}:
          chain(next)
        case Default{m}:
          listed_in(m, cat, key, out, next)

def noted(s: Sub) -> List<&2, Key>:
  match s:
    case Kept{}:
      Nil{}
    case Swapped{k}:
      [k]

def open(r: Res) -> Session:
  match r:
    case Runs{p, s}:
      Session{On{p}, noted(s)}
    case Nothing{}:
      Session{Idle{}, Nil{}}
    case Refused{k}:
      Session{Idle{}, [k]}

def Session.run(s: Session) -> Run:
  match s:
    case Session{run, notes}:
      run

def Session.notes(s: Session) -> List<&2, Key>:
  match s:
    case Session{run, notes}:
      notes
