import Base

def data(l: List<&2, Nat>) -> List<&2, Nat>:
  match l:
    case Nil{}:
      Nil{}
    case b <> rest:
      (1n+b) <> data(rest)

def line(l: List<&2, Nat>) -> List<&2, Nat>:
  List.append(&2, Nat, data(l), [0n])

def render(ls: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match ls:
    case Nil{}:
      Nil{}
    case l <> rest:
      List.append(&2, Nat, line(l), render(rest))

type P is Data:
  P{lines: List<&2, List<&2, Nat>>, tail: List<&2, Nat>}

def P.ls(p: P) -> List<&2, List<&2, Nat>>:
  match p:
    case P{ls, t}:
      ls

def P.tl(p: P) -> List<&2, Nat>:
  match p:
    case P{ls, t}:
      t

def push(c: Nat, ls: List<&2, List<&2, Nat>>, t: List<&2, Nat>) -> P:
  match ls:
    case Nil{}:
      P{Nil{}, c <> t}
    case l <> rest:
      P{(c <> l) <> rest, t}

def byte(b: Nat, p: P) -> P:
  match b:
    case 0n:
      match p:
        case P{ls, t}:
          P{Nil{} <> ls, t}
    case 1n+c:
      match p:
        case P{ls, t}:
          push(c, ls, t)

def parse(f: List<&2, Nat>) -> P:
  match f:
    case Nil{}:
      P{Nil{}, Nil{}}
    case b <> rest:
      byte(b, parse(rest))

def recover(f: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  P.ls(parse(f))

type Disk is Data:
  Absent{}
  Present{bytes: List<&2, Nat>}

def Disk.log(d: Disk) -> List<&2, List<&2, Nat>>:
  match d:
    case Absent{}:
      Nil{}
    case Present{b}:
      recover(b)

type Epoch is Data:
  Epoch{cs: List<&2, List<&2, Nat>>, p: Nat, k: Nat, drop: Bool}

def Epoch.cs(e: Epoch) -> List<&2, List<&2, Nat>>:
  match e:
    case Epoch{cs, p, k, drop}:
      cs

type St is Data:
  St{de: Bool, fe: Bool, log: List<&2, List<&2, Nat>>, pend: Maybe<&2, List<&2, Nat>>, acked: List<&2, List<&2, Nat>>}

def St.acked(s: St) -> List<&2, List<&2, Nat>>:
  match s:
    case St{de, fe, log, pend, acked}:
      acked

def open(d: Disk) -> St:
  match d:
    case Absent{}:
      St{False{}, False{}, Nil{}, None{}, Nil{}}
    case Present{b}:
      St{True{}, True{}, recover(b), None{}, Nil{}}

def parent(s: St) -> St:
  match s:
    case St{de, fe, log, pend, acked}:
      St{True{}, fe, log, pend, acked}

def append(c: List<&2, Nat>, s: St) -> St:
  match s:
    case St{de, fe, log, pend, acked}:
      St{de, fe, log, Some{c}, acked}

def opt(m: Maybe<&2, List<&2, Nat>>) -> List<&2, List<&2, Nat>>:
  match m:
    case None{}:
      Nil{}
    case Some{l}:
      [l]

def flush(s: St) -> St:
  match s:
    case St{de, fe, log, pend, acked}:
      St{de, fe, List.append(&2, List<&2, Nat>, log, opt(pend)), None{}, acked}

def dir(s: St) -> St:
  match s:
    case St{de, fe, log, pend, acked}:
      St{de, True{}, log, pend, acked}

def ack(c: List<&2, Nat>, s: St) -> St:
  match s:
    case St{de, fe, log, pend, acked}:
      St{de, fe, log, pend, List.append(&2, List<&2, Nat>, acked, [c])}

def more(cs: List<&2, List<&2, Nat>>, p: Nat, s: St) -> St:
  match cs:
    case Nil{}:
      s
    case +c <> rest:
      match p:
        case 0n:
          s
        case 1n+p1:
          match p1:
            case 0n:
              append(c, s)
            case 1n+p2:
              more(rest, p2, ack(c, flush(append(c, s))))

def first(cs: List<&2, List<&2, Nat>>, q: Nat, s: St) -> St:
  match cs:
    case Nil{}:
      s
    case +c <> rest:
      match q:
        case 0n:
          s
        case 1n+q1:
          match q1:
            case 0n:
              append(c, s)
            case 1n+q2:
              match q2:
                case 0n:
                  flush(append(c, s))
                case 1n+q3:
                  more(rest, q3, ack(c, dir(flush(append(c, s)))))

def run(d: Disk, cs: List<&2, List<&2, Nat>>, p: Nat) -> St:
  match p:
    case 0n:
      open(d)
    case 1n+q:
      first(cs, q, parent(open(d)))

def cut(k: Nat, m: Maybe<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match m:
    case None{}:
      Nil{}
    case Some{l}:
      List.take(&2, Nat, line(l), k)

def keeps(drop: Bool, de: Bool, fe: Bool) -> Bool:
  match drop:
    case False{}:
      True{}
    case True{}:
      Bool.and(de, fe)

def stays(b: Bool, bytes: List<&2, Nat>) -> Disk:
  match b:
    case True{}:
      Present{bytes}
    case False{}:
      Absent{}

def crash(k: Nat, drop: Bool, s: St) -> Disk:
  match s:
    case St{de, fe, log, pend, acked}:
      stays(keeps(drop, de, fe), List.append(&2, Nat, render(log), cut(k, pend)))

def after(d: Disk, e: Epoch) -> Disk:
  match e:
    case Epoch{cs, p, k, drop}:
      crash(k, drop, run(d, cs, p))

def acked(d: Disk, e: Epoch) -> List<&2, List<&2, Nat>>:
  match e:
    case Epoch{cs, p, k, drop}:
      St.acked(run(d, cs, p))
