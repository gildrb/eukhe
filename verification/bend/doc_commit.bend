import Base

type Op is Data:
  Update{}
  Moving{}

type Fault is Data:
  Clean{}
  Sync{}
  Publish{}
  Remove{}

type Doc is Data:
  Doc{op: Op, changed: Bool, fault: Fault}

type Out is Data:
  Landed{warn: Bool}
  Failed{}

def publish.go(x: Fault, k: Op) -> Out:
  match x:
    case Clean{}:
      Landed{False{}}
    case Sync{}:
      Landed{True{}}
    case Publish{}:
      Failed{}
    case Remove{}:
      match k:
        case Update{}:
          Landed{False{}}
        case Moving{}:
          Landed{True{}}

def publish(f: Doc) -> Out:
  match f:
    case Doc{k, c, x}:
      publish.go(x, k)

def Fault.fails(x: Fault) -> Bool:
  match x:
    case Clean{}:
      False{}
    case Sync{}:
      False{}
    case Publish{}:
      True{}
    case Remove{}:
      False{}

def conflict(fs: List<&2, Doc>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Doc{k, c, x}:
          Bool.or(c, conflict(rest))

def failing(fs: List<&2, Doc>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Doc{k, c, x}:
          Bool.or(Fault.fails(x), failing(rest))

def landed.put(+n: Nat, rest: List<&2, Nat>, o: Out) -> List<&2, Nat>:
  match o:
    case Landed{w}:
      n <> rest
    case Failed{}:
      Nil{}

def landed.go(fs: List<&2, Doc>, +n: Nat) -> List<&2, Nat>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      landed.put(n, landed.go(rest, 1n+n), publish(f))

def landed.pick(c: Bool, fs: List<&2, Doc>) -> List<&2, Nat>:
  match c:
    case True{}:
      Nil{}
    case False{}:
      landed.go(fs, 0n)

def landed(+fs: List<&2, Doc>) -> List<&2, Nat>:
  landed.pick(conflict(fs), fs)

def run.put(o: Out, rest: List<&2, Out>) -> List<&2, Out>:
  match o:
    case Landed{w}:
      Landed{w} <> rest
    case Failed{}:
      [Failed{}]

def run(fs: List<&2, Doc>) -> List<&2, Out>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      run.put(publish(f), run(rest))

type Report is Data:
  Applied{warn: Bool}
  NotWritten{}

def report.put(o: Out, rest: List<&2, Report>) -> List<&2, Report>:
  match o:
    case Landed{w}:
      Applied{w} <> rest
    case Failed{}:
      NotWritten{} <> rest

def report(fs: List<&2, Doc>, os: List<&2, Out>) -> List<&2, Report>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      match os:
        case Nil{}:
          NotWritten{} <> report(rest, Nil{})
        case o <> more:
          report.put(o, report(rest, more))

type Reply is Data:
  Rejected{}
  Answered{files: List<&2, Report>}

def reply.go(os: List<&2, Out>, fs: List<&2, Doc>) -> Reply:
  match os:
    case Nil{}:
      Answered{report(fs, Nil{})}
    case o <> more:
      match o:
        case Landed{w}:
          Answered{report(fs, Landed{w} <> more)}
        case Failed{}:
          Rejected{}

def reply.pick(c: Bool, +fs: List<&2, Doc>) -> Reply:
  match c:
    case True{}:
      Rejected{}
    case False{}:
      reply.go(run(fs), fs)

def reply(+fs: List<&2, Doc>) -> Reply:
  reply.pick(conflict(fs), fs)

def applied(rs: List<&2, Report>, +n: Nat) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Applied{w}:
          n <> applied(rest, 1n+n)
        case NotWritten{}:
          applied(rest, 1n+n)

def reported(r: Reply) -> List<&2, Nat>:
  match r:
    case Rejected{}:
      Nil{}
    case Answered{rs}:
      applied(rs, 0n)

def ids(fs: List<&2, Doc>, +n: Nat) -> List<&2, Nat>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      n <> ids(rest, 1n+n)

def mem(+v: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, v), mem(v, rest))

def drop.put(+x: Nat, rest: List<&2, Nat>, b: Bool) -> List<&2, Nat>:
  match b:
    case True{}:
      rest
    case False{}:
      x <> rest

def drop(+v: Nat, xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      drop.put(x, drop(v, rest), Nat.is_eq(x, v))

def saw(+v: Nat, s: List<&2, Nat>) -> List<&2, Nat>:
  List.take(&2, Nat, v <> drop(v, s), 8n)

def unseen(d: Maybe<&2, Nat>, +s: List<&2, Nat>) -> Bool:
  match d:
    case None{}:
      False{}
    case Some{v}:
      Bool.not(mem(v, s))

type Wt is Data:
  Wt{ok: Bool, disk: Maybe<&2, Nat>, seen: List<&2, Nat>}

def write.go(b: Bool, d: Maybe<&2, Nat>, +s: List<&2, Nat>, +c: Nat) -> Wt:
  match b:
    case True{}:
      Wt{False{}, d, s}
    case False{}:
      Wt{True{}, Some{c}, saw(c, s)}

def write(+d: Maybe<&2, Nat>, +s: List<&2, Nat>, +c: Nat) -> Wt:
  write.go(unseen(d, s), d, s, c)

type Entry is Data:
  Entry{name: Nat, body: Nat}

def has(+n: Nat, es: List<&2, Entry>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Entry{m, g}:
          Bool.or(Nat.is_eq(m, n), has(n, rest))

def get.put(b: Bool, g: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{g}
    case False{}:
      rest

def get(+n: Nat, es: List<&2, Entry>) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      None{}
    case e <> rest:
      match e:
        case Entry{m, g}:
          get.put(Nat.is_eq(m, n), g, get(n, rest))

def rename.put(+t: Nat, +m: Nat, g: Nat, rest: List<&2, Entry>, b: Bool) -> List<&2, Entry>:
  match b:
    case True{}:
      Entry{t, g} <> rest
    case False{}:
      Entry{m, g} <> rest

def rename(+s: Nat, +t: Nat, es: List<&2, Entry>) -> List<&2, Entry>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Entry{+m, g}:
          rename.put(t, m, g, rename(s, t, rest), Nat.is_eq(m, s))

type Mv is Data:
  Mv{ok: Bool, es: List<&2, Entry>}

def Mv.ok(m: Mv) -> Bool:
  match m:
    case Mv{ok, es}:
      ok

def Mv.es(m: Mv) -> List<&2, Entry>:
  match m:
    case Mv{ok, es}:
      es

def move.go(+s: Nat, +t: Nat, taken: Bool, es: List<&2, Entry>) -> Mv:
  match taken:
    case True{}:
      Mv{False{}, es}
    case False{}:
      Mv{True{}, rename(s, t, es)}

def move(+s: Nat, +t: Nat, +es: List<&2, Entry>) -> Mv:
  move.go(s, t, has(t, es), es)

type Sort is Data:
  Own{}
  Foreign{}
  Plain{}

def Sort.own(k: Sort) -> Bool:
  match k:
    case Own{}:
      True{}
    case Foreign{}:
      False{}
    case Plain{}:
      False{}

type Temp is Data:
  Temp{id: Nat, sort: Sort, held: Bool}

def removes(n: Temp) -> Bool:
  match n:
    case Temp{i, k, h}:
      Bool.and(Sort.own(k), Bool.not(h))

def sweep.put(+n: Temp, rest: List<&2, Temp>, b: Bool) -> List<&2, Temp>:
  match b:
    case True{}:
      n <> rest
    case False{}:
      rest

def sweep(ns: List<&2, Temp>) -> List<&2, Temp>:
  match ns:
    case Nil{}:
      Nil{}
    case +n <> rest:
      sweep.put(n, sweep(rest), removes(n))

def same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, v}:
      False{}
    case SCon{x, u} SNil{}:
      False{}
    case SCon{x, u} SCon{y, v}:
      Bool.and(Char.is_eq(x, y), same(u, v))

type Met is Data:
  Met{changed: Bool, taken: Bool}

type Why is Data:
  Changed{}
  Taken{}

type Check is Data:
  Go{}
  Stop{at: Nat, why: Why}

def check.met(changed: Bool, taken: Bool, +n: Nat, rest: Check) -> Check:
  match changed:
    case True{}:
      Stop{n, Changed{}}
    case False{}:
      match taken:
        case True{}:
          Stop{n, Taken{}}
        case False{}:
          rest

def check.go(ms: List<&2, Met>, +n: Nat) -> Check:
  match ms:
    case Nil{}:
      Go{}
    case m <> rest:
      match m:
        case Met{c, t}:
          check.met(c, t, n, check.go(rest, 1n+n))

def check(ms: List<&2, Met>) -> Check:
  check.go(ms, 0n)

type Placed is Data:
  NotPlaced{}
  Placed{synced: Bool}

type Pub is Data:
  Updated{placed: Placed}
  Deleted{removed: Bool}
  Moved{placed: Placed, removed: Bool}

type Warn is Data:
  NoWarn{}
  SyncWarn{}
  RemoveWarn{}

type Outcome is Data:
  Lands{warn: Warn}
  Fails{}

def placed.out(p: Placed) -> Outcome:
  match p:
    case NotPlaced{}:
      Fails{}
    case Placed{s}:
      match s:
        case True{}:
          Lands{NoWarn{}}
        case False{}:
          Lands{SyncWarn{}}

def moved.out(p: Placed, removed: Bool) -> Outcome:
  match p:
    case NotPlaced{}:
      Fails{}
    case Placed{s}:
      match removed:
        case False{}:
          Lands{RemoveWarn{}}
        case True{}:
          placed.out(Placed{s})

def removed.out(r: Bool) -> Outcome:
  match r:
    case True{}:
      Lands{NoWarn{}}
    case False{}:
      Fails{}

def outcome(p: Pub) -> Outcome:
  match p:
    case Updated{x}:
      placed.out(x)
    case Deleted{r}:
      removed.out(r)
    case Moved{x, r}:
      moved.out(x, r)

type Fate is Data:
  Noop{}
  Wrote{out: Outcome}
  Untried{}

type Note is Data:
  Untouched{}
  Written{}
  Unwritten{}
  Skipped{at: Nat}

type Verdict is Data:
  Failure{}
  Summary{files: List<&2, Note>, partial: Bool}

def lands(o: Outcome) -> Bool:
  match o:
    case Lands{w}:
      True{}
    case Fails{}:
      False{}

def fails(o: Outcome) -> Bool:
  Bool.not(lands(o))

def any.landed(fs: List<&2, Fate>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Noop{}:
          any.landed(rest)
        case Wrote{o}:
          Bool.or(lands(o), any.landed(rest))
        case Untried{}:
          any.landed(rest)

def any.failed(fs: List<&2, Fate>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Noop{}:
          any.failed(rest)
        case Wrote{o}:
          Bool.or(fails(o), any.failed(rest))
        case Untried{}:
          any.failed(rest)

def first.put(o: Outcome, +n: Nat, rest: Nat) -> Nat:
  match o:
    case Lands{w}:
      rest
    case Fails{}:
      n

def first.failed(fs: List<&2, Fate>, +n: Nat) -> Nat:
  match fs:
    case Nil{}:
      n
    case f <> rest:
      match f:
        case Noop{}:
          first.failed(rest, 1n+n)
        case Wrote{o}:
          first.put(o, n, first.failed(rest, 1n+n))
        case Untried{}:
          first.failed(rest, 1n+n)

def report.of(+k: Nat, f: Fate) -> Note:
  match f:
    case Noop{}:
      Untouched{}
    case Wrote{o}:
      match o:
        case Lands{w}:
          Written{}
        case Fails{}:
          Unwritten{}
    case Untried{}:
      Skipped{k}

def reports(fs: List<&2, Fate>, +k: Nat) -> List<&2, Note>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      report.of(k, f) <> reports(rest, k)

def unwritten(fs: List<&2, Fate>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Noop{}:
          unwritten(rest)
        case Wrote{o}:
          Bool.or(fails(o), unwritten(rest))
        case Untried{}:
          True{}

def answer.go(rejected: Bool, +fs: List<&2, Fate>) -> Verdict:
  match rejected:
    case True{}:
      Failure{}
    case False{}:
      Summary{reports(fs, first.failed(fs, 0n)), unwritten(fs)}

def answer(+fs: List<&2, Fate>) -> Verdict:
  answer.go(Bool.and(any.failed(fs), Bool.not(any.landed(fs))), fs)

type Base is Data:
  OnSeen{seen: List<&2, String>}
  OnBytes{}

type Disk is Data:
  Absent{}
  Present{digest: String, expected: Bool}

type Gate is Data:
  Proceed{}
  Unseen{}
  Stale{}

def member(+d: String, s: List<&2, String>) -> Bool:
  match s:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(same(x, d), member(d, rest))

def gate.seen(b: Bool) -> Gate:
  match b:
    case True{}:
      Proceed{}
    case False{}:
      Unseen{}

def gate.bytes(b: Bool) -> Gate:
  match b:
    case True{}:
      Proceed{}
    case False{}:
      Stale{}

def gate(b: Base, d: Disk) -> Gate:
  match b:
    case OnSeen{s}:
      match d:
        case Absent{}:
          Proceed{}
        case Present{g, e}:
          gate.seen(member(g, s))
    case OnBytes{}:
      match d:
        case Absent{}:
          Stale{}
        case Present{g, e}:
          gate.bytes(e)

def unsee.put(+x: String, rest: List<&2, String>, b: Bool) -> List<&2, String>:
  match b:
    case True{}:
      rest
    case False{}:
      x <> rest

def unsee(+d: String, s: List<&2, String>) -> List<&2, String>:
  match s:
    case Nil{}:
      Nil{}
    case +x <> rest:
      unsee.put(x, unsee(d, rest), same(x, d))

def seen(+d: String, s: List<&2, String>) -> List<&2, String>:
  List.take(&2, String, d <> unsee(d, s), 8n)

def temp() -> String:
  ".eukhe-tmp-"

def prefix(h: String) -> String:
  String.append(temp(), String.append(h, "-"))

def starts(p: String, s: String) -> Bool:
  match p:
    case SNil{}:
      True{}
    case SCon{c, q}:
      match s:
        case SNil{}:
          False{}
        case SCon{d, t}:
          Bool.and(Char.is_eq(c, d), starts(q, t))

type Ent is Data:
  Ent{name: String, held: Bool}

def sweeps(+p: String, e: Ent) -> Bool:
  match e:
    case Ent{n, h}:
      Bool.and(starts(p, n), Bool.not(h))

def gone.put(+n: Nat, rest: List<&2, Nat>, b: Bool) -> List<&2, Nat>:
  match b:
    case True{}:
      n <> rest
    case False{}:
      rest

def gone.go(+p: String, es: List<&2, Ent>, +n: Nat) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      gone.put(n, gone.go(p, rest, 1n+n), sweeps(p, e))

def gone(h: String, es: List<&2, Ent>) -> List<&2, Nat>:
  gone.go(prefix(h), es, 0n)
