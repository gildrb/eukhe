import Base

type Cls is Data:
  Ia{}
  Bg{}

type Sts is Data:
  Queued{}
  Granted{}
  Held{}
  Preempted{}
  Ended{}

type Tk is Data:
  Tk{c: Cls, s: Sts}

type Lim is Data:
  Unl{}
  Cap{p: Nat}

type St is Data:
  St{lim: Lim, q: Nat, ts: List<&2, Tk>}

type Op is Data:
  Admit{c: Cls}
  Collect{k: Nat}
  Release{k: Nat}
  Depart{k: Nat}
  Limit{lim: Lim, q: Nat}

type Mode is Data:
  Holding{}
  Waiting{}

def Cls.eq(a: Cls, b: Cls) -> Bool:
  match a b:
    case Ia{} Ia{}:
      True{}
    case Ia{} Bg{}:
      False{}
    case Bg{} Ia{}:
      False{}
    case Bg{} Bg{}:
      True{}

def Mode.of(m: Mode, s: Sts) -> Bool:
  match m s:
    case Holding{} Queued{}:
      False{}
    case Holding{} Granted{}:
      True{}
    case Holding{} Held{}:
      True{}
    case Holding{} Preempted{}:
      False{}
    case Holding{} Ended{}:
      False{}
    case Waiting{} Queued{}:
      True{}
    case Waiting{} Granted{}:
      False{}
    case Waiting{} Held{}:
      False{}
    case Waiting{} Preempted{}:
      False{}
    case Waiting{} Ended{}:
      False{}

def hit(+m: Mode, +c: Cls, t: Tk) -> Bool:
  match t:
    case Tk{tc, s}:
      Bool.and(Mode.of(m, s), Cls.eq(c, tc))

def bit(b: Bool, x: Nat) -> Nat:
  match b:
    case False{}:
      x
    case True{}:
      1n+x

def cnt(+m: Mode, +c: Cls, ts: List<&2, Tk>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case h <> r:
      bit(hit(m, c, h), cnt(m, c, r))

def isz(n: Nat) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n+p:
      False{}

def le(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n _:
      True{}
    case 1n+x 0n:
      False{}
    case 1n+x 1n+y:
      le(x, y)

def room(l: Lim, n: Nat) -> Bool:
  match l:
    case Unl{}:
      True{}
    case Cap{p}:
      le(n, p)

def held(+ts: List<&2, Tk>) -> Nat:
  Nat.add(cnt(Holding{}, Ia{}, ts), cnt(Holding{}, Bg{}, ts))

def waits(+ts: List<&2, Tk>) -> Nat:
  Nat.add(cnt(Waiting{}, Ia{}, ts), cnt(Waiting{}, Bg{}, ts))

def pick.go(r: Bool, wi: Nat, hi: Nat, wb: Nat) -> Maybe<&2, Cls>:
  match r wi hi wb:
    case False{} _ _ _:
      None{}
    case True{} 1n+a _ _:
      Some{Ia{}}
    case True{} 0n 1n+b _:
      None{}
    case True{} 0n 0n 0n:
      None{}
    case True{} 0n 0n 1n+d:
      Some{Bg{}}

def pick(+l: Lim, +ts: List<&2, Tk>) -> Maybe<&2, Cls>:
  pick.go(room(l, held(ts)), cnt(Waiting{}, Ia{}, ts), cnt(Holding{}, Ia{}, ts), cnt(Waiting{}, Bg{}, ts))

def mark.at(b: Bool, c: Cls, h: Tk, r: List<&2, Tk>, m: List<&2, Tk>) -> List<&2, Tk>:
  match b:
    case True{}:
      Tk{c, Granted{}} <> r
    case False{}:
      h <> m

def mark(+c: Cls, ts: List<&2, Tk>) -> List<&2, Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case +h <> +r:
      mark.at(hit(Waiting{}, c, h), c, h, r, mark(c, r))

def grant.go(n: Nat, d: Maybe<&2, Cls>, +l: Lim, +ts: List<&2, Tk>) -> List<&2, Tk>:
  match n d:
    case 0n _:
      ts
    case 1n+f None{}:
      ts
    case 1n+f Some{c}:
      +t2 = mark(c, ts)
      grant.go(f, pick(l, t2), l, t2)

def grant(+l: Lim, +ts: List<&2, Tk>) -> List<&2, Tk>:
  grant.go(waits(ts), pick(l, ts), l, ts)

def Tk.preempt(t: Tk) -> Tk:
  match t:
    case Tk{Ia{}, s}:
      Tk{Ia{}, s}
    case Tk{Bg{}, Queued{}}:
      Tk{Bg{}, Queued{}}
    case Tk{Bg{}, Granted{}}:
      Tk{Bg{}, Queued{}}
    case Tk{Bg{}, Held{}}:
      Tk{Bg{}, Preempted{}}
    case Tk{Bg{}, Preempted{}}:
      Tk{Bg{}, Preempted{}}
    case Tk{Bg{}, Ended{}}:
      Tk{Bg{}, Ended{}}

def preempt(ts: List<&2, Tk>) -> List<&2, Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case h <> r:
      Tk.preempt(h) <> preempt(r)

def preempt.on(l: Lim, ts: List<&2, Tk>) -> List<&2, Tk>:
  match l:
    case Unl{}:
      ts
    case Cap{p}:
      preempt(ts)

def admit.ia.st(free: Bool, full: Bool) -> Sts:
  match free full:
    case True{} _:
      Held{}
    case False{} True{}:
      Ended{}
    case False{} False{}:
      Queued{}

def admit.ia(+l: Lim, +q: Nat, +ts: List<&2, Tk>) -> List<&2, Tk>:
  List.append(&2, Tk, preempt.on(l, ts), [Tk{Ia{}, admit.ia.st(Bool.and(isz(cnt(Waiting{}, Ia{}, ts)), room(l, cnt(Holding{}, Ia{}, ts))), le(q, cnt(Waiting{}, Ia{}, ts)))}])

def admit.bg.st(free: Bool) -> Sts:
  match free:
    case True{}:
      Held{}
    case False{}:
      Queued{}

def admit.bg(+l: Lim, +ts: List<&2, Tk>) -> List<&2, Tk>:
  List.append(&2, Tk, ts, [Tk{Bg{}, admit.bg.st(Bool.and(isz(cnt(Holding{}, Ia{}, ts)), Bool.and(isz(cnt(Waiting{}, Ia{}, ts)), Bool.and(isz(cnt(Waiting{}, Bg{}, ts)), room(l, held(ts))))))}])

def put(ts: List<&2, Tk>, k: Nat, x: Sts) -> List<&2, Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case Tk{c, s} <> r:
      match k:
        case 0n:
          Tk{c, x} <> r
        case 1n+p:
          Tk{c, s} <> put(r, p, x)

def get(+ts: List<&2, Tk>, k: Nat) -> Maybe<&2, Tk>:
  List.get(&2, Tk, ts, k)

def collect.at(m: Maybe<&2, Tk>, +l: Lim, +q: Nat, +ts: List<&2, Tk>, k: Nat) -> St:
  match m:
    case None{}:
      St{l, q, ts}
    case Some{Tk{c, Queued{}}}:
      St{l, q, ts}
    case Some{Tk{c, Granted{}}}:
      St{l, q, put(ts, k, Held{})}
    case Some{Tk{c, Held{}}}:
      St{l, q, ts}
    case Some{Tk{c, Preempted{}}}:
      St{l, q, ts}
    case Some{Tk{c, Ended{}}}:
      St{l, q, ts}

def release.at(m: Maybe<&2, Tk>, +l: Lim, +q: Nat, +ts: List<&2, Tk>, k: Nat) -> St:
  match m:
    case None{}:
      St{l, q, ts}
    case Some{Tk{c, Queued{}}}:
      St{l, q, ts}
    case Some{Tk{c, Granted{}}}:
      St{l, q, ts}
    case Some{Tk{c, Held{}}}:
      St{l, q, grant(l, put(ts, k, Ended{}))}
    case Some{Tk{c, Preempted{}}}:
      St{l, q, put(ts, k, Ended{})}
    case Some{Tk{c, Ended{}}}:
      St{l, q, ts}

def leave.at(m: Maybe<&2, Tk>, +l: Lim, +q: Nat, +ts: List<&2, Tk>, k: Nat) -> St:
  match m:
    case None{}:
      St{l, q, ts}
    case Some{Tk{c, Queued{}}}:
      St{l, q, grant(l, put(ts, k, Ended{}))}
    case Some{Tk{c, Granted{}}}:
      St{l, q, grant(l, put(ts, k, Ended{}))}
    case Some{Tk{c, Held{}}}:
      St{l, q, ts}
    case Some{Tk{c, Preempted{}}}:
      St{l, q, ts}
    case Some{Tk{c, Ended{}}}:
      St{l, q, ts}

def step(s: St, o: Op) -> St:
  match s:
    case St{+l, +q, +ts}:
      match o:
        case Admit{Ia{}}:
          St{l, q, admit.ia(l, q, ts)}
        case Admit{Bg{}}:
          St{l, q, admit.bg(l, ts)}
        case Collect{+k}:
          collect.at(get(ts, k), l, q, ts, k)
        case Release{+k}:
          release.at(get(ts, k), l, q, ts, k)
        case Depart{+k}:
          leave.at(get(ts, k), l, q, ts, k)
        case Limit{+l2, q2}:
          St{l2, q2, grant(l2, ts)}

type Lv is Data:
  Lv{k: Nat, c: Cls, s: Sts}

type Live is Data:
  Live{lim: Lim, q: Nat, ts: List<&2, Lv>, next: Nat}

def lv.hit(+m: Mode, +c: Cls, t: Lv) -> Bool:
  match t:
    case Lv{k, tc, s}:
      hit(m, c, Tk{tc, s})

def lv.cnt(+m: Mode, +c: Cls, ts: List<&2, Lv>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case h <> r:
      bit(lv.hit(m, c, h), lv.cnt(m, c, r))

def lv.held(+ts: List<&2, Lv>) -> Nat:
  Nat.add(lv.cnt(Holding{}, Ia{}, ts), lv.cnt(Holding{}, Bg{}, ts))

def lv.waits(+ts: List<&2, Lv>) -> Nat:
  Nat.add(lv.cnt(Waiting{}, Ia{}, ts), lv.cnt(Waiting{}, Bg{}, ts))

def lv.pick(+l: Lim, +ts: List<&2, Lv>) -> Maybe<&2, Cls>:
  pick.go(room(l, lv.held(ts)), lv.cnt(Waiting{}, Ia{}, ts), lv.cnt(Holding{}, Ia{}, ts), lv.cnt(Waiting{}, Bg{}, ts))

def lv.mark.at(b: Bool, c: Cls, h: Lv, r: List<&2, Lv>, m: List<&2, Lv>) -> List<&2, Lv>:
  match b:
    case True{}:
      match h:
        case Lv{k, hc, s}:
          Lv{k, c, Granted{}} <> r
    case False{}:
      h <> m

def lv.mark(+c: Cls, ts: List<&2, Lv>) -> List<&2, Lv>:
  match ts:
    case Nil{}:
      Nil{}
    case +h <> +r:
      lv.mark.at(lv.hit(Waiting{}, c, h), c, h, r, lv.mark(c, r))

def lv.grant.go(n: Nat, d: Maybe<&2, Cls>, +l: Lim, +ts: List<&2, Lv>) -> List<&2, Lv>:
  match n d:
    case 0n _:
      ts
    case 1n+f None{}:
      ts
    case 1n+f Some{c}:
      +t2 = lv.mark(c, ts)
      lv.grant.go(f, lv.pick(l, t2), l, t2)

def lv.grant(+l: Lim, +ts: List<&2, Lv>) -> List<&2, Lv>:
  lv.grant.go(lv.waits(ts), lv.pick(l, ts), l, ts)

def lv.of(k: Nat, t: Tk) -> Lv:
  match t:
    case Tk{c, s}:
      Lv{k, c, s}

def lv.preempt.one(t: Lv) -> Lv:
  match t:
    case Lv{k, c, s}:
      lv.of(k, Tk.preempt(Tk{c, s}))

def lv.preempt(ts: List<&2, Lv>) -> List<&2, Lv>:
  match ts:
    case Nil{}:
      Nil{}
    case h <> r:
      lv.preempt.one(h) <> lv.preempt(r)

def lv.preempt.on(l: Lim, ts: List<&2, Lv>) -> List<&2, Lv>:
  match l:
    case Unl{}:
      ts
    case Cap{p}:
      lv.preempt(ts)

def lv.fresh(s: Sts, k: Nat, c: Cls) -> List<&2, Lv>:
  match s:
    case Queued{}:
      [Lv{k, c, Queued{}}]
    case Granted{}:
      [Lv{k, c, Granted{}}]
    case Held{}:
      [Lv{k, c, Held{}}]
    case Preempted{}:
      [Lv{k, c, Preempted{}}]
    case Ended{}:
      Nil{}

def lv.admit.ia(+l: Lim, +q: Nat, +ts: List<&2, Lv>, k: Nat) -> List<&2, Lv>:
  List.append(&2, Lv, lv.preempt.on(l, ts), lv.fresh(admit.ia.st(Bool.and(isz(lv.cnt(Waiting{}, Ia{}, ts)), room(l, lv.cnt(Holding{}, Ia{}, ts))), le(q, lv.cnt(Waiting{}, Ia{}, ts))), k, Ia{}))

def lv.admit.bg(+l: Lim, +ts: List<&2, Lv>, k: Nat) -> List<&2, Lv>:
  List.append(&2, Lv, ts, lv.fresh(admit.bg.st(Bool.and(isz(lv.cnt(Holding{}, Ia{}, ts)), Bool.and(isz(lv.cnt(Waiting{}, Ia{}, ts)), Bool.and(isz(lv.cnt(Waiting{}, Bg{}, ts)), room(l, lv.held(ts)))))), k, Bg{}))

def lv.find.at(b: Bool, s: Sts, r: Maybe<&2, Sts>) -> Maybe<&2, Sts>:
  match b:
    case True{}:
      Some{s}
    case False{}:
      r

def lv.find(ts: List<&2, Lv>, +k: Nat) -> Maybe<&2, Sts>:
  match ts:
    case Nil{}:
      None{}
    case Lv{+j, c, s} <> r:
      lv.find.at(Nat.is_eq(j, k), s, lv.find(r, k))

def lv.set.at(b: Bool, t: Lv, x: Sts) -> Lv:
  match b:
    case True{}:
      match t:
        case Lv{k, c, s}:
          Lv{k, c, x}
    case False{}:
      t

def lv.set(ts: List<&2, Lv>, +k: Nat, +x: Sts) -> List<&2, Lv>:
  match ts:
    case Nil{}:
      Nil{}
    case Lv{+j, c, s} <> r:
      lv.set.at(Nat.is_eq(j, k), Lv{j, c, s}, x) <> lv.set(r, k, x)

def lv.drop.at(b: Bool, t: Lv, r: List<&2, Lv>) -> List<&2, Lv>:
  match b:
    case True{}:
      r
    case False{}:
      t <> r

def lv.drop(ts: List<&2, Lv>, +k: Nat) -> List<&2, Lv>:
  match ts:
    case Nil{}:
      Nil{}
    case Lv{+j, c, s} <> r:
      lv.drop.at(Nat.is_eq(j, k), Lv{j, c, s}, lv.drop(r, k))

def lv.collect(m: Maybe<&2, Sts>, +ts: List<&2, Lv>, k: Nat) -> List<&2, Lv>:
  match m:
    case Some{Granted{}}:
      lv.set(ts, k, Held{})
    case Some{Queued{}}:
      ts
    case Some{Held{}}:
      ts
    case Some{Preempted{}}:
      ts
    case Some{Ended{}}:
      ts
    case None{}:
      ts

def lv.release(m: Maybe<&2, Sts>, +l: Lim, +ts: List<&2, Lv>, k: Nat) -> List<&2, Lv>:
  match m:
    case Some{Held{}}:
      lv.grant(l, lv.drop(ts, k))
    case Some{Preempted{}}:
      lv.drop(ts, k)
    case Some{Queued{}}:
      ts
    case Some{Granted{}}:
      ts
    case Some{Ended{}}:
      ts
    case None{}:
      ts

def lv.leave(m: Maybe<&2, Sts>, +l: Lim, +ts: List<&2, Lv>, k: Nat) -> List<&2, Lv>:
  match m:
    case Some{Queued{}}:
      lv.grant(l, lv.drop(ts, k))
    case Some{Granted{}}:
      lv.grant(l, lv.drop(ts, k))
    case Some{Held{}}:
      ts
    case Some{Preempted{}}:
      ts
    case Some{Ended{}}:
      ts
    case None{}:
      ts

def Live.step(x: Live, o: Op) -> Live:
  match x:
    case Live{+l, +q, +ts, +n}:
      match o:
        case Admit{Ia{}}:
          Live{l, q, lv.admit.ia(l, q, ts, n), 1n+n}
        case Admit{Bg{}}:
          Live{l, q, lv.admit.bg(l, ts, n), 1n+n}
        case Collect{+k}:
          Live{l, q, lv.collect(lv.find(ts, k), ts, k), n}
        case Release{+k}:
          Live{l, q, lv.release(lv.find(ts, k), l, ts, k), n}
        case Depart{+k}:
          Live{l, q, lv.leave(lv.find(ts, k), l, ts, k), n}
        case Limit{+l2, q2}:
          Live{l2, q2, lv.grant(l2, ts), n}

def Live.new(l: Lim, q: Nat) -> Live:
  Live{l, q, Nil{}, 0n}
