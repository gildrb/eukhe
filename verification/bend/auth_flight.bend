import Base

type Out is Data:
  Ok{c: Nat}
  Err{e: Nat}

type Leg is Data:
  Load{}
  Board{}
  Check{f: Nat}
  Fetch{f: Nat}
  Store{f: Nat, c: Nat}
  Land{f: Nat, o: Out}
  Waiting{f: Nat}
  Served{via: Maybe<&2, Nat>, o: Out}

type Sto is Data:
  Sto{c: Nat, fresh: Bool}

type W is Data:
  W{sto: Sto, fl: Bool, landed: List<&2, Out>, n: Nat}

type St is Data:
  St{w: W, cs: List<&2, Leg>}

type Ev is Data:
  Arrive{}
  Step{k: Nat, ok: Bool}
  Peer{}
  Expire{}

type Adv is Data:
  Adv{l: Leg, w: W}

def Sto.c(s: Sto) -> Nat:
  match s:
    case Sto{c, f}:
      c

def Sto.fresh(s: Sto) -> Bool:
  match s:
    case Sto{c, f}:
      f

def W.sto(w: W) -> Sto:
  match w:
    case W{s, fl, ld, n}:
      s

def W.fl(w: W) -> Bool:
  match w:
    case W{s, fl, ld, n}:
      fl

def W.landed(w: W) -> List<&2, Out>:
  match w:
    case W{s, fl, ld, n}:
      ld

def W.n(w: W) -> Nat:
  match w:
    case W{s, fl, ld, n}:
      n

def St.w(s: St) -> W:
  match s:
    case St{w, cs}:
      w

def St.cs(s: St) -> List<&2, Leg>:
  match s:
    case St{w, cs}:
      cs

def Adv.l(a: Adv) -> Leg:
  match a:
    case Adv{l, w}:
      l

def Adv.w(a: Adv) -> W:
  match a:
    case Adv{l, w}:
      w

def adv.load(s: Sto, +w: W) -> Adv:
  match s:
    case Sto{c, fresh}:
      match fresh:
        case True{}:
          Adv{Served{None{}, Ok{c}}, w}
        case False{}:
          Adv{Board{}, w}

def adv.board(w: W) -> Adv:
  match w:
    case W{s, fl, +ld, n}:
      match fl:
        case True{}:
          Adv{Waiting{List.length(&2, Out, ld)}, W{s, True{}, ld, n}}
        case False{}:
          Adv{Check{List.length(&2, Out, ld)}, W{s, True{}, ld, n}}

def adv.check(+f: Nat, s: Sto, +w: W) -> Adv:
  match s:
    case Sto{c, fresh}:
      match fresh:
        case True{}:
          Adv{Land{f, Ok{c}}, w}
        case False{}:
          Adv{Fetch{f}, w}

def adv.fetch(+f: Nat, w: W, ok: Bool) -> Adv:
  match w:
    case W{s, fl, ld, +n}:
      match ok:
        case True{}:
          Adv{Store{f, 1n+n}, W{s, fl, ld, 1n+n}}
        case False{}:
          Adv{Land{f, Err{1n+n}}, W{s, fl, ld, 1n+n}}

def adv.store(+f: Nat, +c: Nat, w: W) -> Adv:
  match w:
    case W{s, fl, ld, n}:
      match s:
        case Sto{+p, fresh}:
          match fresh:
            case True{}:
              Adv{Land{f, Ok{p}}, W{Sto{p, True{}}, fl, ld, n}}
            case False{}:
              Adv{Land{f, Ok{c}}, W{Sto{c, True{}}, fl, ld, n}}

def adv.land(+f: Nat, +o: Out, w: W) -> Adv:
  match w:
    case W{s, fl, ld, n}:
      Adv{Served{Some{f}, o}, W{s, False{}, List.append(&2, Out, ld, [o]), n}}

def adv.wait.got(+f: Nat, m: Maybe<&2, Out>, +w: W) -> Adv:
  match m:
    case None{}:
      Adv{Waiting{f}, w}
    case Some{o}:
      Adv{Served{Some{f}, o}, w}

def adv.wait(+f: Nat, +w: W) -> Adv:
  adv.wait.got(f, List.get(&2, Out, W.landed(w), f), w)

def adv(l: Leg, ok: Bool, +w: W) -> Adv:
  match l:
    case Load{}:
      adv.load(W.sto(w), w)
    case Board{}:
      adv.board(w)
    case Check{f}:
      adv.check(f, W.sto(w), w)
    case Fetch{f}:
      adv.fetch(f, w, ok)
    case Store{f, c}:
      adv.store(f, c, w)
    case Land{f, o}:
      adv.land(f, o, w)
    case Waiting{f}:
      adv.wait(f, w)
    case Served{v, o}:
      Adv{Served{v, o}, w}

def put(+k: Nat, a: Adv, +cs: List<&2, Leg>) -> St:
  match a:
    case Adv{l, w}:
      St{w, List.append(&2, Leg, List.take(&2, Leg, cs, k), l <> List.drop(&2, Leg, cs, 1n+k))}

def step.at(m: Maybe<&2, Leg>, +k: Nat, ok: Bool, +w: W, +cs: List<&2, Leg>) -> St:
  match m:
    case None{}:
      St{w, cs}
    case Some{l}:
      put(k, adv(l, ok, w), cs)

def step(s: St, e: Ev) -> St:
  match s:
    case St{w, +cs}:
      match w:
        case W{sto, +fl, +ld, +n}:
          match sto:
            case Sto{+c, +fresh}:
              match e:
                case Arrive{}:
                  St{W{Sto{c, fresh}, fl, ld, n}, List.append(&2, Leg, cs, [Load{}])}
                case Step{+k, ok}:
                  step.at(List.get(&2, Leg, cs, k), k, ok, W{Sto{c, fresh}, fl, ld, n}, cs)
                case Peer{}:
                  St{W{Sto{1n+c, True{}}, fl, ld, n}, cs}
                case Expire{}:
                  St{W{Sto{c, False{}}, fl, ld, n}, cs}

type At is Data:
  Loads{}
  Checks{}
  Fetches{}
  Stores{}
  Waits{}

type Cl is Data:
  Cl{k: Nat, p: String, at: At}

type Desk is Data:
  Desk{cs: List<&2, Cl>, m: Nat}

type Fd is Data:
  LoadFresh{}
  LoadExpired{}
  LoadFailed{}
  CheckFresh{}
  CheckExpired{}
  FetchOk{}
  FetchFailed{}
  Stored{}

type DEv is Data:
  Comes{p: String}
  Found{k: Nat, fd: Fd}
  Unwinds{k: Nat}
  Joiners{p: String}

type Act is Data:
  DoLoad{}
  DoCheck{}
  DoFetch{}
  DoStore{}
  DoWait{}
  DoDone{}
  DoFail{e: String}

type To is Data:
  To{k: Nat, a: Act}

type DOut is Data:
  Acts{xs: List<&2, To>}
  Joined{j: Maybe<&2, Nat>}
  Off{}

type DRes is Data:
  DRes{d: Desk, o: DOut}

def Desk.new() -> Desk:
  Desk{Nil{}, 0n}

def Cl.k(x: Cl) -> Nat:
  match x:
    case Cl{k, p, a}:
      k

def gone(p: String) -> String:
  String.append("the token refresh of ", String.append(p, " ended without an outcome"))

def leads(a: At) -> Bool:
  match a:
    case Loads{}:
      False{}
    case Checks{}:
      True{}
    case Fetches{}:
      True{}
    case Stores{}:
      True{}
    case Waits{}:
      False{}

def At.tag(a: At) -> Nat:
  match a:
    case Loads{}:
      0n
    case Checks{}:
      1n
    case Fetches{}:
      2n
    case Stores{}:
      3n
    case Waits{}:
      4n

def Fd.tag(fd: Fd) -> Nat:
  match fd:
    case LoadFresh{}:
      0n
    case LoadExpired{}:
      0n
    case LoadFailed{}:
      0n
    case CheckFresh{}:
      1n
    case CheckExpired{}:
      1n
    case FetchOk{}:
      2n
    case FetchFailed{}:
      2n
    case Stored{}:
      3n

def find.at(hit: Bool, x: Cl, r: Maybe<&2, Cl>) -> Maybe<&2, Cl>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      r

def find(+k: Nat, cs: List<&2, Cl>) -> Maybe<&2, Cl>:
  match cs:
    case Nil{}:
      None{}
    case +x <> t:
      find.at(Nat.is_eq(Cl.k(x), k), x, find(k, t))

def set.at(hit: Bool, x: Cl, +a: At, t: List<&2, Cl>, r: List<&2, Cl>) -> List<&2, Cl>:
  match hit:
    case True{}:
      match x:
        case Cl{j, p, o}:
          Cl{j, p, a} <> t
    case False{}:
      x <> r

def set(+k: Nat, +a: At, cs: List<&2, Cl>) -> List<&2, Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> +t:
      set.at(Nat.is_eq(Cl.k(x), k), x, a, t, set(k, a, t))

def cut.at(hit: Bool, x: Cl, t: List<&2, Cl>, r: List<&2, Cl>) -> List<&2, Cl>:
  match hit:
    case True{}:
      t
    case False{}:
      x <> r

def cut(+k: Nat, cs: List<&2, Cl>) -> List<&2, Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> +t:
      cut.at(Nat.is_eq(Cl.k(x), k), x, t, cut(k, t))

def waits(+p: String, x: Cl) -> Bool:
  match x:
    case Cl{j, q, a}:
      match a:
        case Loads{}:
          False{}
        case Checks{}:
          False{}
        case Fetches{}:
          False{}
        case Stores{}:
          False{}
        case Waits{}:
          String.eq(q, p)

def lead(+p: String, x: Cl) -> Bool:
  match x:
    case Cl{j, q, a}:
      Bool.and(leads(a), String.eq(q, p))

def inflight(+p: String, cs: List<&2, Cl>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case +x <> t:
      Bool.or(lead(p, x), inflight(p, t))

def unwait.at(hit: Bool, x: Cl, r: List<&2, Cl>) -> List<&2, Cl>:
  match hit:
    case True{}:
      r
    case False{}:
      x <> r

def unwait(+p: String, cs: List<&2, Cl>) -> List<&2, Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      unwait.at(waits(p, x), x, unwait(p, t))

def wake.at(hit: Bool, x: Cl, +a: Act, r: List<&2, To>) -> List<&2, To>:
  match hit:
    case True{}:
      To{Cl.k(x), a} <> r
    case False{}:
      r

def wake(+p: String, +a: Act, cs: List<&2, Cl>) -> List<&2, To>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      wake.at(waits(p, x), x, a, wake(p, a, t))

def joined.at(hit: Bool, r: Nat) -> Nat:
  match hit:
    case True{}:
      1n+r
    case False{}:
      r

def joined(+p: String, cs: List<&2, Cl>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case +x <> t:
      joined.at(waits(p, x), joined(p, t))

def land(+k: Nat, +p: String, cs: List<&2, Cl>, m: Nat) -> DRes:
  +rest = cut(k, cs)
  DRes{Desk{unwait(p, rest), m}, Acts{To{k, DoDone{}} <> wake(p, DoDone{}, rest)}}

def board(fl: Bool, +k: Nat, cs: List<&2, Cl>, m: Nat) -> DRes:
  match fl:
    case True{}:
      DRes{Desk{set(k, Waits{}, cs), m}, Acts{[To{k, DoWait{}}]}}
    case False{}:
      DRes{Desk{set(k, Checks{}, cs), m}, Acts{[To{k, DoCheck{}}]}}

def found.go(fd: Fd, +k: Nat, +p: String, +cs: List<&2, Cl>, +m: Nat) -> DRes:
  match fd:
    case LoadFresh{}:
      DRes{Desk{cut(k, cs), m}, Acts{[To{k, DoDone{}}]}}
    case LoadExpired{}:
      board(inflight(p, cs), k, cs, m)
    case LoadFailed{}:
      DRes{Desk{cut(k, cs), m}, Acts{[To{k, DoDone{}}]}}
    case CheckFresh{}:
      land(k, p, cs, m)
    case CheckExpired{}:
      DRes{Desk{set(k, Fetches{}, cs), m}, Acts{[To{k, DoFetch{}}]}}
    case FetchOk{}:
      DRes{Desk{set(k, Stores{}, cs), m}, Acts{[To{k, DoStore{}}]}}
    case FetchFailed{}:
      land(k, p, cs, m)
    case Stored{}:
      land(k, p, cs, m)

def found.fit(fit: Bool, fd: Fd, +k: Nat, +p: String, +cs: List<&2, Cl>, +m: Nat) -> DRes:
  match fit:
    case True{}:
      found.go(fd, k, p, cs, m)
    case False{}:
      DRes{Desk{cs, m}, Off{}}

def found(r: Maybe<&2, Cl>, +fd: Fd, +k: Nat, +cs: List<&2, Cl>, +m: Nat) -> DRes:
  match r:
    case None{}:
      DRes{Desk{cs, m}, Off{}}
    case Some{x}:
      match x:
        case Cl{j, p, a}:
          found.fit(Nat.is_eq(At.tag(a), Fd.tag(fd)), fd, k, p, cs, m)

def unwind.at(lead: Bool, +k: Nat, +p: String, cs: List<&2, Cl>, m: Nat) -> DRes:
  match lead:
    case True{}:
      +rest = cut(k, cs)
      DRes{Desk{unwait(p, rest), m}, Acts{wake(p, DoFail{gone(p)}, rest)}}
    case False{}:
      DRes{Desk{cut(k, cs), m}, Acts{Nil{}}}

def unwind(r: Maybe<&2, Cl>, +k: Nat, +cs: List<&2, Cl>, +m: Nat) -> DRes:
  match r:
    case None{}:
      DRes{Desk{cs, m}, Off{}}
    case Some{x}:
      match x:
        case Cl{j, p, a}:
          unwind.at(leads(a), k, p, cs, m)

def joiners(fl: Bool, +p: String, cs: List<&2, Cl>) -> Maybe<&2, Nat>:
  match fl:
    case True{}:
      Some{joined(p, cs)}
    case False{}:
      None{}

def desk.step(d: Desk, e: DEv) -> DRes:
  match d:
    case Desk{+cs, +m}:
      match e:
        case Comes{p}:
          DRes{Desk{Cl{m, p, Loads{}} <> cs, 1n+m}, Acts{[To{m, DoLoad{}}]}}
        case Found{+k, fd}:
          found(find(k, cs), fd, k, cs, m)
        case Unwinds{+k}:
          unwind(find(k, cs), k, cs, m)
        case Joiners{+p}:
          DRes{Desk{cs, m}, Joined{joiners(inflight(p, cs), p, cs)}}

type Read is Data:
  Unread{}
  NoCred{}
  NotOauth{}
  Oauth{exp: Nat}

type Ask is Data:
  AskLoad{}
  AskCheck{}
  AskStore{}

type Query is Data:
  Query{a: Ask, now: Nat, r: Read}

type Verdict is Data:
  Serve{}
  Refresh{}
  Refuse{}
  KeepPeer{}
  Write{}

def judge.fresh(a: Ask, fresh: Bool) -> Verdict:
  match a:
    case AskLoad{}:
      match fresh:
        case True{}:
          Serve{}
        case False{}:
          Refresh{}
    case AskCheck{}:
      match fresh:
        case True{}:
          Serve{}
        case False{}:
          Refresh{}
    case AskStore{}:
      match fresh:
        case True{}:
          KeepPeer{}
        case False{}:
          Write{}

def judge.none(a: Ask) -> Verdict:
  match a:
    case AskLoad{}:
      Refuse{}
    case AskCheck{}:
      Refresh{}
    case AskStore{}:
      Write{}

def judge(q: Query) -> Verdict:
  match q:
    case Query{a, now, r}:
      match r:
        case Unread{}:
          judge.none(a)
        case NoCred{}:
          judge.none(a)
        case NotOauth{}:
          judge.none(a)
        case Oauth{exp}:
          judge.fresh(a, Nat.is_lt(now, exp))

def le(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n _:
      True{}
    case 1n+p 0n:
      False{}
    case 1n+p 1n+q:
      le(p, q)

def After(+c: Nat, +s: St, ok: Bool) -> Type:
  +k = List.length(&2, Leg, St.cs(s))
  +stored = Sto.c(W.sto(St.w(s)))
  ({List.get(&2, Leg, St.cs(step(step(s, Arrive{}), Step{k, ok})), k) == Some{Served{None{}, Ok{stored}}} : Maybe<&2, Leg>} & {le(c, stored) == True{} : Bool})

def St.new() -> St:
  St{W{Sto{0n, False{}}, False{}, Nil{}, 0n}, Nil{}}

def go(evs: List<&2, Ev>, s: St) -> St:
  match evs:
    case Nil{}:
      s
    case e <> rest:
      go(rest, step(s, e))

def run(evs: List<&2, Ev>) -> St:
  go(evs, St.new())
