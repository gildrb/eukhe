import Base

type Sort is Data:
  Leftover{}
  Lock{dir: Bool}
  Store{}
  Plain{}
  Other{}

type Node is Data:
  Node{id: Nat, sort: Sort, held: Bool, stale: Bool, open: Bool}

def Sort.swept(k: Sort) -> Bool:
  match k:
    case Leftover{}:
      True{}
    case Lock{d}:
      Bool.not(d)
    case Store{}:
      False{}
    case Plain{}:
      False{}
    case Other{}:
      False{}

def removes(n: Node) -> Bool:
  match n:
    case Node{i, k, h, s, o}:
      Bool.and(o, Bool.and(Bool.not(h), Bool.and(s, Sort.swept(k))))

def sweep.put(+n: Node, rest: List<&2, Node>, b: Bool) -> List<&2, Node>:
  match b:
    case True{}:
      n <> rest
    case False{}:
      rest

def sweep(ns: List<&2, Node>) -> List<&2, Node>:
  match ns:
    case Nil{}:
      Nil{}
    case +n <> rest:
      sweep.put(n, sweep(rest), removes(n))

type Ent is Data:
  Dir{name: Nat, main: Bool, hidden: Bool, cwd: Bool}
  Legacy{stem: Nat, header: Bool}

def mem(+n: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, n), mem(n, rest))

def dirn(+n: Nat, es: List<&2, Ent>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Dir{m, a, h, c}:
          Bool.or(Nat.is_eq(m, n), dirn(n, rest))
        case Legacy{s, r}:
          dirn(n, rest)

def keep.put(+n: Nat, rest: List<&2, Nat>, b: Bool) -> List<&2, Nat>:
  match b:
    case True{}:
      n <> rest
    case False{}:
      rest

def durables(es: List<&2, Ent>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Dir{+m, a, h, c}:
          keep.put(m, durables(rest), Bool.and(a, Bool.and(Bool.not(h), c)))
        case Legacy{s, r}:
          durables(rest)

def legacies(+all: List<&2, Ent>, es: List<&2, Ent>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Dir{m, a, h, c}:
          legacies(all, rest)
        case Legacy{+s, r}:
          keep.put(s, legacies(all, rest), Bool.and(r, Bool.not(dirn(s, all))))

def listing(+es: List<&2, Ent>) -> List<&2, Nat>:
  List.append(&2, Nat, durables(es), legacies(es, es))

def imported(+s: Nat, es: List<&2, Ent>) -> List<&2, Ent>:
  List.append(&2, Ent, es, [Dir{s, True{}, False{}, True{}}])

type Verdict is Data:
  Moved{}
  Taken{}

def settle(taken: Bool) -> Verdict:
  match taken:
    case True{}:
      Taken{}
    case False{}:
      Moved{}

type Name is Data:
  Utf{s: String}
  Raw{}

type Form is Data:
  KDir{main: Bool}
  KFile{}
  KOther{}

type Seen is Data:
  Seen{name: Name, kind: Form}

def ch.is(c: Char, x: U32) -> Bool:
  match c:
    case Chr{y}:
      U32.is_eq(y, x)

def ch.in(+c: Char, cs: String) -> Bool:
  match cs:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.or(Char.is_eq(c, x), ch.in(c, t))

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

def named(+s: String, n: Name) -> Bool:
  match n:
    case Utf{t}:
      same(t, s)
    case Raw{}:
      False{}

def has_name(+s: String, es: List<&2, Seen>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Seen{n, k}:
          Bool.or(named(s, n), has_name(s, rest))

def kept_if(ok: Bool, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match ok:
    case True{}:
      m
    case False{}:
      None{}

def unprefix(p: String, s: String) -> Maybe<&2, String>:
  match p:
    case SNil{}:
      Some{s}
    case SCon{x, pt}:
      match s:
        case SNil{}:
          None{}
        case SCon{y, st}:
          kept_if(Char.is_eq(x, y), unprefix(pt, st))

def unsuffix.here(b: Bool, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match b:
    case True{}:
      Some{""}
    case False{}:
      m

def unsuffix.cons(c: Char, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{r}:
      Some{SCon{c, r}}

def unsuffix(+p: String, +s: String) -> Maybe<&2, String>:
  match s:
    case SNil{}:
      unsuffix.here(String.is_empty(p), None{})
    case SCon{c, t}:
      unsuffix.here(same(SCon{c, t}, p), unsuffix.cons(c, unsuffix(p, t)))

type Split is Data:
  Split{before: String, after: String}

def cut.cons(c: Char, p: Split) -> Maybe<&2, Split>:
  match p:
    case Split{b, a}:
      Some{Split{SCon{c, b}, a}}

def cut.dot(d: Bool, t: String) -> Maybe<&2, Split>:
  match d:
    case True{}:
      Some{Split{SNil{}, t}}
    case False{}:
      None{}

def cut.put(r: Maybe<&2, Split>, d: Bool, c: Char, t: String) -> Maybe<&2, Split>:
  match r:
    case Some{p}:
      cut.cons(c, p)
    case None{}:
      cut.dot(d, t)

def cut(w: String) -> Maybe<&2, Split>:
  match w:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      cut.put(cut(t), ch.is(c, 46), c, t)

def hex(c: Char) -> Bool:
  ch.in(c, "0123456789abcdef")

def hexn(n: Nat, s: String) -> Bool:
  match n:
    case 0n:
      String.is_empty(s)
    case 1n+k:
      match s:
        case SNil{}:
          False{}
        case SCon{c, t}:
          Bool.and(hex(c), hexn(k, t))

def uuid(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      hexn(32n, s)

def tail(+a: String) -> Bool:
  Bool.or(uuid(unprefix("import-", a)), Bool.or(uuid(unprefix("fork-", a)), uuid(unprefix("deleted-", a))))

def swept.parts(p: Split) -> Bool:
  match p:
    case Split{b, a}:
      Bool.and(Bool.not(String.is_empty(b)), tail(a))

def swept.cut(m: Maybe<&2, Split>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{p}:
      swept.parts(p)

def swept(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.and(ch.is(c, 46), swept.cut(cut(t)))

type Met is Data:
  MKeep{}
  MDescend{}
  MLeftover{}
  MOrphan{}

def met.dir(sw: Bool, main: Bool) -> Met:
  match sw:
    case True{}:
      MLeftover{}
    case False{}:
      match main:
        case True{}:
          MKeep{}
        case False{}:
          MDescend{}

def met.lock(sw: Bool, there: Bool) -> Met:
  match sw:
    case True{}:
      match there:
        case True{}:
          MKeep{}
        case False{}:
          MOrphan{}
    case False{}:
      MKeep{}

def met.file(m: Maybe<&2, String>, all: List<&2, Seen>) -> Met:
  match m:
    case None{}:
      MKeep{}
    case Some{+x}:
      met.lock(swept(x), has_name(x, all))

def met.utf(k: Form, +s: String, all: List<&2, Seen>) -> Met:
  match k:
    case KDir{main}:
      met.dir(swept(s), main)
    case KFile{}:
      met.file(unsuffix(".lock", s), all)
    case KOther{}:
      MKeep{}

def met.raw(k: Form) -> Met:
  match k:
    case KDir{main}:
      met.dir(False{}, main)
    case KFile{}:
      MKeep{}
    case KOther{}:
      MKeep{}

def met(e: Seen, all: List<&2, Seen>) -> Met:
  match e:
    case Seen{n, k}:
      match n:
        case Utf{s}:
          met.utf(k, s, all)
        case Raw{}:
          met.raw(k)

def meet.go(es: List<&2, Seen>, +all: List<&2, Seen>) -> List<&2, Met>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      met(e, all) <> meet.go(rest, all)

def meet(+es: List<&2, Seen>) -> List<&2, Met>:
  meet.go(es, es)

type Lock is Data:
  LHeld{}
  LFree{}
  LAbsent{}

type Cand is Data:
  CDir{}
  CLock{}

type Time is Data:
  Time{secs: Nat, nanos: Nat}

type Plan is Data:
  PKeep{}
  PRmDir{}
  PRmDirLock{}
  PRmFile{}

def day() -> Nat:
  86400n

def stale(+now: Time, t: Time) -> Bool:
  match now:
    case Time{+ns, nn}:
      match t:
        case Time{ts, tn}:
          +d = Nat.add(ts, day())
          Bool.or(Nat.is_lt(d, ns), Bool.and(Nat.is_eq(d, ns), Nat.is_le(tn, nn)))

def stale_all(+now: Time, ts: List<&2, Time>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> rest:
      Bool.and(stale(now, t), stale_all(now, rest))

def judge.free(c: Cand, l: Lock) -> Plan:
  match c:
    case CDir{}:
      match l:
        case LHeld{}:
          PKeep{}
        case LFree{}:
          PRmDirLock{}
        case LAbsent{}:
          PRmDir{}
    case CLock{}:
      match l:
        case LHeld{}:
          PKeep{}
        case LFree{}:
          PRmFile{}
        case LAbsent{}:
          PKeep{}

def judge.go(old: Bool, c: Cand, l: Lock) -> Plan:
  match old:
    case True{}:
      judge.free(c, l)
    case False{}:
      PKeep{}

def judge(c: Cand, l: Lock, +now: Time, own: Time, inner: List<&2, Time>) -> Plan:
  judge.go(stale_all(now, own <> inner), c, l)

type Entry is Data:
  Entry{name: Nat, tag: Nat}

type Pub is Data:
  Pub{ok: Bool, es: List<&2, Entry>}

def has(+n: Nat, es: List<&2, Entry>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Entry{m, t}:
          Bool.or(Nat.is_eq(m, n), has(n, rest))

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

def publish.go(+s: Nat, +t: Nat, taken: Bool, es: List<&2, Entry>) -> Pub:
  match taken:
    case True{}:
      Pub{False{}, es}
    case False{}:
      Pub{True{}, rename(s, t, es)}

def publish(+s: Nat, +t: Nat, +es: List<&2, Entry>) -> Pub:
  publish.go(s, t, has(t, es), es)

def Pub.ok(p: Pub) -> Bool:
  match p:
    case Pub{ok, es}:
      ok
