import Base

type Code is Data:
  Code{hi: U32, lo: U32}

type JEv is Data:
  Out{n: Nat}
  Quit{code: Code}
  Kill{}
  Tick{}

type End is Data:
  Exited{code: Code}
  Killed{}

type J is Data:
  Live{kept: Nat, dropped: Nat}
  Ended{kept: Nat, dropped: Nat, end: End}

def J.kept(j: J) -> Nat:
  match j:
    case Live{k, d}:
      k
    case Ended{k, d, e}:
      k

def J.dropped(j: J) -> Nat:
  match j:
    case Live{k, d}:
      d
    case Ended{k, d, e}:
      d

def J.done(j: J) -> Bool:
  match j:
    case Live{k, d}:
      False{}
    case Ended{k, d, e}:
      True{}

def take(cap: Maybe<&2, Nat>, +kept: Nat, +n: Nat) -> Nat:
  match cap:
    case None{}:
      n
    case Some{c}:
      Nat.min(n, Nat.sub(c, kept))

def out(+cap: Maybe<&2, Nat>, +k: Nat, d: Nat, +n: Nat) -> J:
  +t = take(cap, k, n)
  Live{Nat.add(k, t), Nat.add(d, Nat.sub(n, t))}

def step(+cap: Maybe<&2, Nat>, j: J, e: JEv) -> J:
  match j:
    case Ended{k, d, x}:
      Ended{k, d, x}
    case Live{k, d}:
      match e:
        case Out{n}:
          out(cap, k, d, n)
        case Quit{c}:
          Ended{k, d, Exited{c}}
        case Kill{}:
          Ended{k, d, Killed{}}
        case Tick{}:
          Live{k, d}

def ends.of(j: J, e: JEv) -> List<&2, End>:
  match j:
    case Ended{k, d, x}:
      Nil{}
    case Live{k, d}:
      match e:
        case Out{n}:
          Nil{}
        case Quit{c}:
          [Exited{c}]
        case Kill{}:
          [Killed{}]
        case Tick{}:
          Nil{}

def J.total(j: J) -> Nat:
  match j:
    case Live{k, d}:
      Nat.add(k, d)
    case Ended{k, d, e}:
      Nat.add(k, d)

def feed.ev(+t: Nat, +k: Nat, +d: Nat, e: JEv) -> JEv:
  match e:
    case Out{n}:
      Out{Nat.min(n, Nat.sub(Nat.sub(t, k), d))}
    case Quit{c}:
      Quit{c}
    case Kill{}:
      Kill{}
    case Tick{}:
      Tick{}

def feed(+t: Nat, +cap: Maybe<&2, Nat>, j: J, e: JEv) -> J:
  match j:
    case Live{+k, +d}:
      step(cap, Live{k, d}, feed.ev(t, k, d, e))
    case Ended{k, d, x}:
      Ended{k, d, x}

def go(es: List<&2, JEv>, +cap: Maybe<&2, Nat>, j: J) -> J:
  match es:
    case Nil{}:
      j
    case e <> rest:
      go(rest, cap, step(cap, j, e))

def ends.go(es: List<&2, JEv>, +cap: Maybe<&2, Nat>, +j: J) -> List<&2, End>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      List.append(&2, End, ends.of(j, e), ends.go(rest, cap, step(cap, j, e)))

def run(+cap: Maybe<&2, Nat>, es: List<&2, JEv>) -> J:
  go(es, cap, Live{0n, 0n})

def ends(+cap: Maybe<&2, Nat>, es: List<&2, JEv>) -> List<&2, End>:
  ends.go(es, cap, Live{0n, 0n})

def produced(es: List<&2, JEv>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Out{n}:
          Nat.add(n, produced(rest))
        case Quit{c}:
          0n
        case Kill{}:
          0n
        case Tick{}:
          produced(rest)

def has_end(es: List<&2, JEv>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Out{n}:
          has_end(rest)
        case Quit{c}:
          True{}
        case Kill{}:
          True{}
        case Tick{}:
          has_end(rest)

def once(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

type Wait is Data:
  Settled{end: End}
  Detached{}

def wait(es: List<&2, JEv>, left: Nat) -> Maybe<&2, Wait>:
  match es:
    case Nil{}:
      match left:
        case 0n:
          Some{Detached{}}
        case 1n+l:
          None{}
    case e <> rest:
      match e:
        case Out{n}:
          match left:
            case 0n:
              Some{Detached{}}
            case 1n+l:
              wait(rest, 1n+l)
        case Quit{c}:
          match left:
            case 0n:
              Some{Detached{}}
            case 1n+l:
              Some{Settled{Exited{c}}}
        case Kill{}:
          match left:
            case 0n:
              Some{Detached{}}
            case 1n+l:
              Some{Settled{Killed{}}}
        case Tick{}:
          match left:
            case 0n:
              Some{Detached{}}
            case 1n+l:
              wait(rest, l)

def ticks(es: List<&2, JEv>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Out{n}:
          ticks(rest)
        case Quit{c}:
          ticks(rest)
        case Kill{}:
          ticks(rest)
        case Tick{}:
          1n+ticks(rest)

type Slot is Data:
  Slot{id: Nat, running: Bool}

def Slot.id(s: Slot) -> Nat:
  match s:
    case Slot{i, r}:
      i

def Slot.running(s: Slot) -> Bool:
  match s:
    case Slot{i, r}:
      r

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

def stop.at(held: Bool, s: Slot) -> Slot:
  match held:
    case True{}:
      s
    case False{}:
      match s:
        case Slot{i, r}:
          Slot{i, False{}}

def rewind(js: List<&2, Slot>, +keep: List<&2, Nat>) -> List<&2, Slot>:
  match js:
    case Nil{}:
      Nil{}
    case +s <> rest:
      stop.at(elem(keep, Slot.id(s)), s) <> rewind(rest, keep)

def running_in(js: List<&2, Slot>, +keep: List<&2, Nat>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case +s <> rest:
      Bool.and(Bool.or(Bool.not(Slot.running(s)), elem(keep, Slot.id(s))), running_in(rest, keep))

def b.eq(a: Bool, b: Bool) -> Bool:
  match a b:
    case True{} True{}:
      True{}
    case True{} False{}:
      False{}
    case False{} True{}:
      False{}
    case False{} False{}:
      True{}

def kept(js: List<&2, Slot>, ks: List<&2, Slot>, +keep: List<&2, Nat>) -> Bool:
  match js ks:
    case Nil{} Nil{}:
      True{}
    case Nil{} k <> kr:
      False{}
    case j <> jr Nil{}:
      False{}
    case +j <> jr +k <> kr:
      Bool.and(Bool.or(Bool.not(elem(keep, Slot.id(j))), Bool.and(Nat.is_eq(Slot.id(j), Slot.id(k)), b.eq(Slot.running(j), Slot.running(k)))), kept(jr, kr, keep))

type Seen is Data:
  Seen{running: Bool, after: Maybe<&2, Nat>}

def held(target: Maybe<&2, Nat>, after: Maybe<&2, Nat>) -> Bool:
  match target:
    case None{}:
      False{}
    case Some{t}:
      match after:
        case None{}:
          True{}
        case Some{a}:
          Nat.is_lt(a, t)

def kill.of(target: Maybe<&2, Nat>, s: Seen) -> Bool:
  match s:
    case Seen{r, a}:
      Bool.and(r, Bool.not(held(target, a)))

def kills(js: List<&2, Seen>, +target: Maybe<&2, Nat>) -> List<&2, Bool>:
  match js:
    case Nil{}:
      Nil{}
    case s <> rest:
      kill.of(target, s) <> kills(rest, target)

type Turn is Data:
  Waits{}
  Settles{}
  Detaches{}

def poll(due: Bool, ready: Bool) -> Turn:
  match due:
    case True{}:
      Detaches{}
    case False{}:
      match ready:
        case True{}:
          Settles{}
        case False{}:
          Waits{}
