import Base

type Msg is Data:
  Other{}
  Custom{kind: String, stamp: String}

type Seen is Data:
  Seen{sid: String, stamp: String}

type Ask is Data:
  Shows{sid: String, m: Msg}
  Notes{sid: String, ms: List<&2, Msg>}

type Ans is Data:
  Shown{b: Bool}
  Noted{}

def restore_kind() -> String:
  "ipython_state_restored"

def same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{d, u}:
      False{}
    case SCon{c, t} SNil{}:
      False{}
    case SCon{c, t} SCon{d, u}:
      Bool.and(Char.is_eq(c, d), same(t, u))

def notice.of(hit: Bool, s: String) -> Maybe<&2, String>:
  match hit:
    case True{}:
      Some{s}
    case False{}:
      None{}

def notice(m: Msg) -> Maybe<&2, String>:
  match m:
    case Other{}:
      None{}
    case Custom{k, s}:
      notice.of(same(k, restore_kind()), s)

def held(rs: List<&2, Seen>, +sid: String, +s: String) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> t:
      match r:
        case Seen{a, b}:
          Bool.or(Bool.and(same(a, sid), same(b, s)), held(t, sid, s))

def visible.at(rs: List<&2, Seen>, +sid: String, n: Maybe<&2, String>) -> Bool:
  match n:
    case None{}:
      True{}
    case Some{s}:
      Bool.not(held(rs, sid, s))

def visible(rs: List<&2, Seen>, +sid: String, m: Msg) -> Bool:
  visible.at(rs, sid, notice(m))

def record.one(n: Maybe<&2, String>, +sid: String, rs: List<&2, Seen>) -> List<&2, Seen>:
  match n:
    case None{}:
      rs
    case Some{s}:
      Seen{sid, s} <> rs

def record.go(ms: List<&2, Msg>, +sid: String, rs: List<&2, Seen>) -> List<&2, Seen>:
  match ms:
    case Nil{}:
      rs
    case m <> t:
      record.go(t, sid, record.one(notice(m), sid, rs))

def record(rs: List<&2, Seen>, +sid: String, ms: List<&2, Msg>) -> List<&2, Seen>:
  record.go(ms, sid, rs)

def answer(+rs: List<&2, Seen>, q: Ask) -> List<&2, Seen> & Ans:
  match q:
    case Shows{sid, m}:
      (rs, Shown{visible(rs, sid, m)})
    case Notes{sid, ms}:
      (record(rs, sid, ms), Noted{})

type N is Data:
  N{seen: Bool, shown: Nat}

type Ev is Data:
  Restore{}
  Live{}
  Reconnect{}

def shows(seen: Bool) -> Bool:
  Bool.not(seen)

def show.put(b: Bool, s: Bool, c: Nat) -> N:
  match b:
    case True{}:
      N{True{}, 1n+c}
    case False{}:
      N{s, c}

def show(n: N) -> N:
  match n:
    case N{+s, c}:
      show.put(shows(s), s, c)

def rebuild(ns: List<&2, N>) -> List<&2, N>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> t:
      show(n) <> rebuild(t)

def live.at(t: List<&2, N>, n: N) -> List<&2, N>:
  match t:
    case Nil{}:
      show(n) <> Nil{}
    case m <> u:
      n <> live.at(u, m)

def live(ns: List<&2, N>) -> List<&2, N>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> t:
      live.at(t, n)

def step(ns: List<&2, N>, e: Ev) -> List<&2, N>:
  match e:
    case Restore{}:
      List.append(&2, N, ns, [N{False{}, 0n}])
    case Live{}:
      live(ns)
    case Reconnect{}:
      rebuild(ns)

def go(evs: List<&2, Ev>, ns: List<&2, N>) -> List<&2, N>:
  match evs:
    case Nil{}:
      ns
    case e <> rest:
      go(rest, step(ns, e))

def run(evs: List<&2, Ev>) -> List<&2, N>:
  go(evs, Nil{})
