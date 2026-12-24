import Base

type Cfg is Data:
  Cfg{stall: Nat, fails: Nat}

def Cfg.stall(c: Cfg) -> Nat:
  match c:
    case Cfg{s, f}:
      s

def Cfg.fails(c: Cfg) -> Nat:
  match c:
    case Cfg{s, f}:
      f

type W is Data:
  W{tok: Maybe<&2, Nat>, left: Nat, tries: Nat}

def W.tok(w: W) -> Maybe<&2, Nat>:
  match w:
    case W{t, l, n}:
      t

def W.left(w: W) -> Nat:
  match w:
    case W{t, l, n}:
      l

def W.tries(w: W) -> Nat:
  match w:
    case W{t, l, n}:
      n

def W.fresh(+cfg: Cfg, t: Maybe<&2, Nat>) -> W:
  W{t, Cfg.stall(cfg), Cfg.fails(cfg)}

type Obs is Data:
  Busy{tok: Maybe<&2, Nat>}
  PollFailed{}
  Answered{replied: Bool}
  Broke{}
  Gone{}

type Report is Data:
  Completed{}
  Failed{}
  Cancelled{}
  Stalled{}
  Unreachable{}

type Next is Data:
  Watch{w: W}
  Owe{k: Report}
  Quiet{}

def Next.watching(x: Next) -> Bool:
  match x:
    case Watch{w}:
      True{}
    case Owe{k}:
      False{}
    case Quiet{}:
      False{}

def moved.some(tok: Maybe<&2, Nat>, +x: Nat) -> Bool:
  match tok:
    case None{}:
      True{}
    case Some{y}:
      Bool.not(Nat.is_eq(y, x))

def moved(tok: Maybe<&2, Nat>, t: Maybe<&2, Nat>) -> Bool:
  match t:
    case None{}:
      False{}
    case Some{x}:
      moved.some(tok, x)

def spend(rest: Nat, tok: Maybe<&2, Nat>, tries: Nat) -> Next:
  match rest:
    case 0n:
      Owe{Stalled{}}
    case 1n+p:
      Watch{W{tok, 1n+p, tries}}

def lost(w: W, +e: Nat) -> Next:
  match w:
    case W{tok, left, tries}:
      match tries:
        case 0n:
          Owe{Unreachable{}}
        case 1n+p:
          match p:
            case 0n:
              Owe{Unreachable{}}
            case 1n+q:
              spend(Nat.sub(left, e), tok, 1n+q)

def busy(news: Bool, +cfg: Cfg, w: W, t: Maybe<&2, Nat>, +e: Nat) -> Next:
  match news:
    case True{}:
      Watch{W.fresh(cfg, t)}
    case False{}:
      match w:
        case W{tok, left, tries}:
          spend(Nat.sub(left, e), tok, Cfg.fails(cfg))

def settled(replied: Bool) -> Next:
  match replied:
    case True{}:
      Quiet{}
    case False{}:
      Owe{Completed{}}

def look(+cfg: Cfg, +w: W, +e: Nat, o: Obs) -> Next:
  match o:
    case Busy{+t}:
      busy(moved(W.tok(w), t), cfg, w, t, e)
    case PollFailed{}:
      lost(w, e)
    case Answered{r}:
      settled(r)
    case Broke{}:
      Owe{Failed{}}
    case Gone{}:
      Owe{Failed{}}

type Hush is Data:
  Same{dt: Nat}
  Miss{dt: Nat}

def Hush.look(+cfg: Cfg, +w: W, h: Hush) -> Next:
  match h:
    case Same{dt}:
      look(cfg, w, 1n+dt, Busy{W.tok(w)})
    case Miss{dt}:
      look(cfg, w, 1n+dt, PollFailed{})

def hush.step(+cfg: Cfg, h: Hush, x: Next) -> Next:
  match x:
    case Watch{w}:
      Hush.look(cfg, w, h)
    case Owe{k}:
      Owe{k}
    case Quiet{}:
      Quiet{}

def hush(hs: List<&2, Hush>, +cfg: Cfg, x: Next) -> Next:
  match hs:
    case Nil{}:
      x
    case h <> t:
      hush(t, cfg, hush.step(cfg, h, x))

type Fate is Data:
  Queued{}
  Withdrawn{}
  Placed{}
  Read{}

type Sub is Data:
  Sub{id: Nat, fate: Fate}

type Ph is Data:
  Watching{w: W}
  Owing{k: Report, n: Nat}
  Ended{}

type St is Data:
  St{ph: Ph, cut: Maybe<&2, Bool>, open: Bool, inbox: List<&2, Sub>}

def St.init(+cfg: Cfg) -> St:
  St{Watching{W.fresh(cfg, None{})}, None{}, True{}, Nil{}}

def St.ph(s: St) -> Ph:
  match s:
    case St{ph, c, o, i}:
      ph

def St.inbox(s: St) -> List<&2, Sub>:
  match s:
    case St{ph, c, o, i}:
      i

def St.owed(s: St) -> Nat:
  match s:
    case St{ph, c, o, i}:
      match ph:
        case Watching{w}:
          0n
        case Owing{k, n}:
          n
        case Ended{}:
          0n

def Ph.owing(ph: Ph) -> Bool:
  match ph:
    case Watching{w}:
      False{}
    case Owing{k, n}:
      True{}
    case Ended{}:
      False{}

type Act is Data:
  Place{m: Nat}
  Pull{m: Nat}
  PullAll{}

def Act.hit(hit: Bool, f: Fate) -> Fate:
  match hit:
    case True{}:
      f
    case False{}:
      Queued{}

def Act.queued(a: Act, +i: Nat) -> Fate:
  match a:
    case Place{m}:
      Act.hit(Nat.is_eq(i, m), Placed{})
    case Pull{m}:
      Act.hit(Nat.is_eq(i, m), Withdrawn{})
    case PullAll{}:
      Withdrawn{}

def Fate.act(a: Act, +i: Nat, f: Fate) -> Fate:
  match f:
    case Queued{}:
      Act.queued(a, i)
    case Withdrawn{}:
      Withdrawn{}
    case Placed{}:
      Placed{}
    case Read{}:
      Read{}

def act(inbox: List<&2, Sub>, +a: Act) -> List<&2, Sub>:
  match inbox:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Sub{+i, f}:
          Sub{i, Fate.act(a, i, f)} <> act(rest, a)

def fate.here(same: Bool, f: Fate) -> Maybe<&2, Fate>:
  match same:
    case True{}:
      Some{f}
    case False{}:
      None{}

def fate(inbox: List<&2, Sub>, +n: Nat) -> Maybe<&2, Fate>:
  match inbox:
    case Nil{}:
      None{}
    case s <> rest:
      match s:
        case Sub{+i, f}:
          Maybe.or(&2, Fate, fate.here(Nat.is_eq(i, n), f), fate(rest, n))

def owe.new(open: Bool, k: Report, +n: Nat, inbox: List<&2, Sub>) -> St:
  match open:
    case True{}:
      St{Owing{k, n}, None{}, True{}, Sub{n, Queued{}} <> inbox}
    case False{}:
      St{Owing{k, n}, None{}, False{}, inbox}

def owe(f: Maybe<&2, Fate>, k: Report, +n: Nat, open: Bool, inbox: List<&2, Sub>) -> St:
  match f:
    case None{}:
      owe.new(open, k, n, inbox)
    case Some{x}:
      match x:
        case Queued{}:
          St{Owing{k, n}, None{}, open, inbox}
        case Withdrawn{}:
          St{Owing{k, 1n+n}, None{}, open, inbox}
        case Placed{}:
          St{Ended{}, None{}, open, inbox}
        case Read{}:
          St{Ended{}, None{}, open, inbox}

def Fate.read(f: Fate) -> Fate:
  match f:
    case Queued{}:
      Read{}
    case Withdrawn{}:
      Read{}
    case Placed{}:
      Placed{}
    case Read{}:
      Read{}

def read.at(same: Bool, +n: Nat, s: Sub, rest: List<&2, Sub>) -> List<&2, Sub>:
  match same:
    case True{}:
      match s:
        case Sub{i, f}:
          Sub{i, Fate.read(f)} <> rest
    case False{}:
      Sub{n, Read{}} <> s <> rest

def read.sub(inbox: List<&2, Sub>, +n: Nat) -> List<&2, Sub>:
  match inbox:
    case Nil{}:
      [Sub{n, Read{}}]
    case s <> rest:
      match s:
        case Sub{+i, f}:
          read.at(Nat.is_eq(i, n), n, Sub{i, f}, rest)

def read(ph: Ph, +inbox: List<&2, Sub>) -> List<&2, Sub>:
  match ph:
    case Watching{w}:
      inbox
    case Owing{k, +n}:
      read.sub(inbox, n)
    case Ended{}:
      inbox

def cut.ph(ph: Ph, del: Bool) -> Ph:
  match ph:
    case Watching{w}:
      match del:
        case True{}:
          Owing{Cancelled{}, 1n}
        case False{}:
          Ended{}
    case Owing{k, n}:
      Owing{k, n}
    case Ended{}:
      Ended{}

def watched(x: Next) -> Ph:
  match x:
    case Watch{w}:
      Watching{w}
    case Owe{k}:
      Owing{k, 1n}
    case Quiet{}:
      Ended{}

def task.run(+cfg: Cfg, ph: Ph, open: Bool, +inbox: List<&2, Sub>, +dt: Nat, o: Obs) -> St:
  match ph:
    case Watching{w}:
      St{watched(look(cfg, w, 1n+dt, o)), None{}, open, inbox}
    case Owing{k, +n}:
      owe(fate(inbox, n), k, n, open, inbox)
    case Ended{}:
      St{Ended{}, None{}, open, inbox}

def task(+cfg: Cfg, ph: Ph, cut: Maybe<&2, Bool>, open: Bool, +inbox: List<&2, Sub>, +dt: Nat, o: Obs) -> St:
  match cut:
    case None{}:
      task.run(cfg, ph, open, inbox, dt, o)
    case Some{del}:
      St{cut.ph(ph, del), None{}, open, inbox}

def mark(cut: Maybe<&2, Bool>, del: Bool) -> Maybe<&2, Bool>:
  match cut:
    case None{}:
      Some{del}
    case Some{d}:
      Some{Bool.or(d, del)}

type Ev is Data:
  Poll{dt: Nat, o: Obs}
  Deliver{m: Nat}
  Withdraw{m: Nat}
  Abort{}
  Shut{}
  Reopen{}
  Cut{del: Bool}
  Collect{}

def step(+cfg: Cfg, s: St, e: Ev) -> St:
  match s:
    case St{+ph, cut, open, +inbox}:
      match e:
        case Poll{dt, o}:
          task(cfg, ph, cut, open, inbox, dt, o)
        case Deliver{m}:
          St{ph, cut, open, act(inbox, Place{m})}
        case Withdraw{m}:
          St{ph, cut, open, act(inbox, Pull{m})}
        case Abort{}:
          St{ph, cut, open, act(inbox, PullAll{})}
        case Shut{}:
          St{ph, cut, False{}, act(inbox, PullAll{})}
        case Reopen{}:
          St{ph, cut, True{}, inbox}
        case Cut{del}:
          St{ph, mark(cut, del), open, inbox}
        case Collect{}:
          St{ph, cut, open, read(ph, inbox)}

def run(evs: List<&2, Ev>, +cfg: Cfg, s: St) -> St:
  match evs:
    case Nil{}:
      s
    case e <> t:
      run(t, cfg, step(cfg, s, e))

def Fate.placed(f: Fate) -> Nat:
  match f:
    case Queued{}:
      0n
    case Withdrawn{}:
      0n
    case Placed{}:
      1n
    case Read{}:
      0n

def Fate.live(f: Fate) -> Nat:
  match f:
    case Queued{}:
      1n
    case Withdrawn{}:
      0n
    case Placed{}:
      1n
    case Read{}:
      0n

def Fate.queued(f: Fate) -> Nat:
  match f:
    case Queued{}:
      1n
    case Withdrawn{}:
      0n
    case Placed{}:
      0n
    case Read{}:
      0n

def Fate.read_n(f: Fate) -> Nat:
  match f:
    case Queued{}:
      0n
    case Withdrawn{}:
      0n
    case Placed{}:
      0n
    case Read{}:
      1n

def placed(inbox: List<&2, Sub>) -> Nat:
  match inbox:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Sub{i, f}:
          Nat.add(Fate.placed(f), placed(rest))

def live(inbox: List<&2, Sub>) -> Nat:
  match inbox:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Sub{i, f}:
          Nat.add(Fate.live(f), live(rest))

def queued(inbox: List<&2, Sub>) -> Nat:
  match inbox:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Sub{i, f}:
          Nat.add(Fate.queued(f), queued(rest))

def reads(inbox: List<&2, Sub>) -> Nat:
  match inbox:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Sub{i, f}:
          Nat.add(Fate.read_n(f), reads(rest))

def St.placed(s: St) -> Nat:
  placed(St.inbox(s))

def St.queued(s: St) -> Nat:
  queued(St.inbox(s))

def St.read(s: St) -> Nat:
  reads(St.inbox(s))

def St.reached(+s: St) -> Nat:
  Nat.add(St.placed(s), St.read(s))

def Ev.cut(e: Ev) -> Nat:
  match e:
    case Poll{dt, o}:
      0n
    case Deliver{m}:
      0n
    case Withdraw{m}:
      1n
    case Abort{}:
      1n
    case Shut{}:
      1n
    case Reopen{}:
      0n
    case Cut{d}:
      0n
    case Collect{}:
      0n

def cuts(evs: List<&2, Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> t:
      Nat.add(cuts(t), Ev.cut(e))

def misses(ds: List<&2, Nat>) -> List<&2, Hush>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> t:
      Miss{d} <> misses(t)

def within(+cfg: Cfg, x: Next) -> Bool:
  match x:
    case Watch{+w}:
      Bool.and(Nat.is_le(W.left(w), Cfg.stall(cfg)), Nat.is_le(W.tries(w), Cfg.fails(cfg)))
    case Owe{k}:
      True{}
    case Quiet{}:
      True{}

type Mode is Data:
  Inbox{}
  Silent{}

type Call is Data:
  Watches{w: W}
  Reports{k: Report}
  Settles{why: Maybe<&2, Report>}

def call.owe(m: Mode, k: Report) -> Call:
  match m:
    case Inbox{}:
      Reports{k}
    case Silent{}:
      Settles{Some{k}}

def call.of(x: Next, m: Mode) -> Call:
  match x:
    case Watch{w}:
      Watches{w}
    case Owe{k}:
      call.owe(m, k)
    case Quiet{}:
      Settles{None{}}

def verdict(+cfg: Cfg, +w: W, +e: Nat, o: Obs, m: Mode) -> Call:
  call.of(look(cfg, w, e, o), m)

def Call.reports(c: Call) -> Bool:
  match c:
    case Watches{w}:
      False{}
    case Reports{k}:
      True{}
    case Settles{why}:
      False{}

type Move is Data:
  Submit{n: Nat}
  Await{}
  Resubmit{n: Nat}
  Delivered{}

def owe.next.fate(x: Fate, +n: Nat) -> Move:
  match x:
    case Queued{}:
      Await{}
    case Withdrawn{}:
      Resubmit{1n+n}
    case Placed{}:
      Delivered{}
    case Read{}:
      Delivered{}

def owe.next(f: Maybe<&2, Fate>, +n: Nat) -> Move:
  match f:
    case None{}:
      Submit{n}
    case Some{x}:
      owe.next.fate(x, n)

def owe.do(mv: Move, k: Report, +n: Nat, open: Bool, inbox: List<&2, Sub>) -> St:
  match mv:
    case Submit{m}:
      owe.new(open, k, m, inbox)
    case Await{}:
      St{Owing{k, n}, None{}, open, inbox}
    case Resubmit{m}:
      St{Owing{k, m}, None{}, open, inbox}
    case Delivered{}:
      St{Ended{}, None{}, open, inbox}
