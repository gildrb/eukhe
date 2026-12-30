import Base

type Cfg is Data:
  Cfg{k: Nat, w: Nat, base: Nat, max: Nat}

def Cfg.k(c: Cfg) -> Nat:
  match c:
    case Cfg{k, w, b, m}:
      k

def Cfg.w(c: Cfg) -> Nat:
  match c:
    case Cfg{k, w, b, m}:
      w

type Verdict is Data:
  Relaunch{failure: Nat, backoff: Nat}
  GiveUp{failures: Nat}

type St is Data:
  St{ages: List<&2, Nat>, n: Nat}

def St.n(s: St) -> Nat:
  match s:
    case St{a, n}:
      n

def St.ages(s: St) -> List<&2, Nat>:
  match s:
    case St{a, n}:
      a

def St.empty() -> St:
  St{Nil{}, 0n}

def older(+g: Nat, ages: List<&2, Nat>) -> List<&2, Nat>:
  match ages:
    case Nil{}:
      Nil{}
    case a <> t:
      Nat.add(g, a) <> older(g, t)

def keep.put(b: Bool, a: Nat, r: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      a <> r
    case False{}:
      r

def keep(+w: Nat, ages: List<&2, Nat>) -> List<&2, Nat>:
  match ages:
    case Nil{}:
      Nil{}
    case +a <> t:
      keep.put(Nat.is_lt(a, w), a, keep(w, t))

def kept(+c: Cfg, +g: Nat, ages: List<&2, Nat>) -> List<&2, Nat>:
  keep(Cfg.w(c), older(g, ages))

def step.put(+k: List<&2, Nat>) -> St:
  St{0n <> k, 1n+List.length(&2, Nat, k)}

def step(+c: Cfg, s: St, +g: Nat) -> St:
  match s:
    case St{a, n}:
      step.put(kept(c, g, a))

def go(+c: Cfg, gs: List<&2, Nat>, s: St) -> St:
  match gs:
    case Nil{}:
      s
    case +g <> rest:
      go(c, rest, step(c, s, g))

def failures(+c: Cfg, gs: List<&2, Nat>) -> Nat:
  St.n(go(c, gs, St.empty()))

def backoff.cap(le: Bool, x: Nat, m: Nat) -> Nat:
  match le:
    case True{}:
      x
    case False{}:
      m

def backoff.go(e: Nat, +m: Nat, +x: Nat) -> Nat:
  match e:
    case 0n:
      x
    case 1n+p:
      +d = Nat.add(x, x)
      backoff.go(p, m, backoff.cap(Nat.is_le(d, m), d, m))

def backoff(+c: Cfg, n: Nat) -> Nat:
  match c:
    case Cfg{k, w, +b, +m}:
      backoff.go(Nat.min(Nat.sub(n, 1n), 7n), m, backoff.cap(Nat.is_le(b, m), b, m))

def verdict.put(over: Bool, +c: Cfg, +n: Nat) -> Verdict:
  match over:
    case True{}:
      GiveUp{n}
    case False{}:
      Relaunch{n, backoff(c, n)}

def verdict(+c: Cfg, +n: Nat) -> Verdict:
  verdict.put(Nat.is_lt(Cfg.k(c), n), c, n)

def gives_up(v: Verdict) -> Bool:
  match v:
    case Relaunch{f, b}:
      False{}
    case GiveUp{f}:
      True{}

type Decision is Data:
  Decision{st: St, verdict: Verdict}

def decide.put(+c: Cfg, +s: St) -> Decision:
  Decision{s, verdict(c, St.n(s))}

def decide(+c: Cfg, s: St, +g: Nat) -> Decision:
  decide.put(c, step(c, s, g))

def Decision.st(d: Decision) -> St:
  match d:
    case Decision{s, v}:
      s

def Decision.verdict(d: Decision) -> Verdict:
  match d:
    case Decision{s, v}:
      v

def span.go(gs: List<&2, Nat>, c: Nat) -> Nat:
  match gs:
    case Nil{}:
      c
    case g <> rest:
      span.go(rest, Nat.add(g, c))

def span(gs: List<&2, Nat>) -> Nat:
  span.go(gs, 0n)

type Tm is Data:
  Tm{snap: Nat, host: Nat, kstep: Nat, kterm: Nat, kverify: Nat, harness: Nat, wterm: Nat, wverify: Nat, margin: Nat, refresh: Nat, boot: Nat, relaunch: Nat, startup: Nat, check: Nat, slack: Nat, k: Nat, bmax: Nat, loop: Nat, qanswer: Nat}
