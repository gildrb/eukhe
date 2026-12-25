import Base
import ./wire.bend as W

type Mode is Data:
  Resume{}
  Stop{}

type Dedup is Data:
  Undeclared{}
  Lasting{}

type Policy is Data:
  Never{}
  Safe{}
  Keyed{d: Dedup, cap: Nat}

type Seen is Data:
  Dark{}
  Landed{}
  Clean{}

type Rec is Data:
  Intended{}
  Started{}
  Finished{}
  Unknown{}
  Unstarted{}

type Life is Data:
  Absent{}
  Pending{}
  Running{again: Nat}
  Ran{}
  Unsure{}
  Void{}

type Verdict is Data:
  Skip{}
  Launch{}
  Adopt{}
  Interrupt{}
  Abandon{}
  Settled{}

def life.fresh(r: Rec) -> Life:
  match r:
    case Intended{}:
      Pending{}
    case Started{}:
      Running{0n}
    case Finished{}:
      Ran{}
    case Unknown{}:
      Unsure{}
    case Unstarted{}:
      Void{}

def life.launched(r: Rec, again: Nat) -> Life:
  match r:
    case Intended{}:
      Running{again}
    case Started{}:
      Running{1n+again}
    case Finished{}:
      Ran{}
    case Unknown{}:
      Unsure{}
    case Unstarted{}:
      Void{}

def life.step(l: Life, r: Rec) -> Life:
  match l:
    case Absent{}:
      life.fresh(r)
    case Pending{}:
      life.fresh(r)
    case Running{again}:
      life.launched(r, again)
    case Ran{}:
      Ran{}
    case Unsure{}:
      Unsure{}
    case Void{}:
      Void{}

def life.go(j: List<&2, Rec>, l: Life) -> Life:
  match j:
    case Nil{}:
      l
    case Con{r, t}:
      life.go(t, life.step(l, r))

def life(j: List<&2, Rec>) -> Life:
  life.go(j, Absent{})

def keyed(cap: Nat, again: Nat) -> Verdict:
  match cap:
    case 0n:
      Interrupt{}
    case 1n+c:
      match again:
        case 0n:
          Launch{}
        case 1n+a:
          keyed(c, a)

def dedup(d: Dedup, cap: Nat, again: Nat) -> Verdict:
  match d:
    case Undeclared{}:
      Interrupt{}
    case Lasting{}:
      keyed(cap, again)

def unrun(m: Mode) -> Verdict:
  match m:
    case Resume{}:
      Launch{}
    case Stop{}:
      Abandon{}

def dark(m: Mode, p: Policy, again: Nat) -> Verdict:
  match m:
    case Resume{}:
      match p:
        case Never{}:
          Interrupt{}
        case Safe{}:
          Launch{}
        case Keyed{d, cap}:
          dedup(d, cap, again)
    case Stop{}:
      Interrupt{}

def started(s: Seen, m: Mode, p: Policy, again: Nat) -> Verdict:
  match s:
    case Dark{}:
      dark(m, p, again)
    case Landed{}:
      Adopt{}
    case Clean{}:
      unrun(m)

def recover(l: Life, s: Seen, m: Mode, p: Policy) -> Verdict:
  match l:
    case Absent{}:
      Skip{}
    case Pending{}:
      unrun(m)
    case Running{again}:
      started(s, m, p, again)
    case Ran{}:
      Settled{}
    case Unsure{}:
      Settled{}
    case Void{}:
      Settled{}

def key(scope: String, id: String) -> String:
  W.put_str(scope, W.put_str(id, ""))
