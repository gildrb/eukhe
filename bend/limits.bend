import Base
import ./budget.bend as B

type Run is Data:
  Interactive{}
  Headless{}
  Sdk{}
  Scheduled{}
  Loop{}
  Autoresearch{}

type Auth is Data:
  Plan{}
  ApiKey{}
  Local{}

type Toggle is Data:
  Off{}
  On{}

type Val is Data:
  Unset{}
  At{n: Nat}
  Unlimited{}

type Lims is Data:
  Lims{cost: Val, tok: Val, ms: Val, calls: Val, reqs: Val}

type Src is Data:
  UntilFinished{}
  Set{}
  LimitsProfile{}
  Profile{}
  Preset{i: Nat}

type Srcs is Data:
  Srcs{cost: Src, tok: Src, ms: Src, calls: Src, reqs: Src}

type Filled is Data:
  Filled{lims: Lims, srcs: Srcs}

type Scale is Data:
  Quick{}
  Deep{}

def table_ms(k: Run) -> Nat:
  match k:
    case Interactive{}:
      14400000n
    case Headless{}:
      14400000n
    case Sdk{}:
      14400000n
    case Scheduled{}:
      3600000n
    case Loop{}:
      28800000n
    case Autoresearch{}:
      43200000n

def table_calls(k: Run) -> Nat:
  match k:
    case Interactive{}:
      4000n
    case Headless{}:
      4000n
    case Sdk{}:
      4000n
    case Scheduled{}:
      4000n
    case Loop{}:
      8000n
    case Autoresearch{}:
      12000n

def table_reqs(k: Run) -> Nat:
  match k:
    case Interactive{}:
      3200n
    case Headless{}:
      3200n
    case Sdk{}:
      3200n
    case Scheduled{}:
      3200n
    case Loop{}:
      6400n
    case Autoresearch{}:
      9600n

def table_calls.of(+k: Run, a: Auth) -> Val:
  match a:
    case Plan{}:
      At{table_calls(k)}
    case ApiKey{}:
      At{table_calls(k)}
    case Local{}:
      Unset{}

def profile(+k: Run, a: Auth) -> Lims:
  Lims{Unset{}, Unset{}, At{table_ms(k)}, table_calls.of(k, a), At{table_reqs(k)}}

def preset_ms(s: Scale, k: Run) -> Nat:
  match s:
    case Quick{}:
      match k:
        case Interactive{}:
          3600000n
        case Headless{}:
          3600000n
        case Sdk{}:
          3600000n
        case Scheduled{}:
          900000n
        case Loop{}:
          7200000n
        case Autoresearch{}:
          10800000n
    case Deep{}:
      match k:
        case Interactive{}:
          57600000n
        case Headless{}:
          57600000n
        case Sdk{}:
          57600000n
        case Scheduled{}:
          14400000n
        case Loop{}:
          115200000n
        case Autoresearch{}:
          172800000n

def preset_calls(s: Scale, k: Run) -> Nat:
  match s:
    case Quick{}:
      match k:
        case Interactive{}:
          1000n
        case Headless{}:
          1000n
        case Sdk{}:
          1000n
        case Scheduled{}:
          1000n
        case Loop{}:
          2000n
        case Autoresearch{}:
          3000n
    case Deep{}:
      match k:
        case Interactive{}:
          16000n
        case Headless{}:
          16000n
        case Sdk{}:
          16000n
        case Scheduled{}:
          16000n
        case Loop{}:
          32000n
        case Autoresearch{}:
          48000n

def preset_reqs(s: Scale, k: Run) -> Nat:
  match s:
    case Quick{}:
      match k:
        case Interactive{}:
          800n
        case Headless{}:
          800n
        case Sdk{}:
          800n
        case Scheduled{}:
          800n
        case Loop{}:
          1600n
        case Autoresearch{}:
          2400n
    case Deep{}:
      match k:
        case Interactive{}:
          12800n
        case Headless{}:
          12800n
        case Sdk{}:
          12800n
        case Scheduled{}:
          12800n
        case Loop{}:
          25600n
        case Autoresearch{}:
          38400n

def preset_calls.of(+s: Scale, +k: Run, a: Auth) -> Val:
  match a:
    case Plan{}:
      At{preset_calls(s, k)}
    case ApiKey{}:
      At{preset_calls(s, k)}
    case Local{}:
      Unset{}

def preset(+s: Scale, +k: Run, a: Auth) -> Lims:
  Lims{Unset{}, Unset{}, At{preset_ms(s, k)}, preset_calls.of(s, k, a), At{preset_reqs(s, k)}}

def Lims.cost(l: Lims) -> Val:
  match l:
    case Lims{c, t, m, n, r}:
      c

def Lims.tok(l: Lims) -> Val:
  match l:
    case Lims{c, t, m, n, r}:
      t

def Lims.ms(l: Lims) -> Val:
  match l:
    case Lims{c, t, m, n, r}:
      m

def Lims.calls(l: Lims) -> Val:
  match l:
    case Lims{c, t, m, n, r}:
      n

def Lims.reqs(l: Lims) -> Val:
  match l:
    case Lims{c, t, m, n, r}:
      r

def get(d: B.Dim, l: Lims) -> Val:
  match d:
    case B.Cost{}:
      Lims.cost(l)
    case B.Tok{}:
      Lims.tok(l)
    case B.Time{}:
      Lims.ms(l)
    case B.Calls{}:
      Lims.calls(l)
    case B.Reqs{}:
      Lims.reqs(l)

type Pick is Data:
  Pick{v: Val, src: Src}

def last.take(v: Val, i: Nat, acc: Maybe<&2, Pick>) -> Maybe<&2, Pick>:
  match v:
    case Unset{}:
      acc
    case At{n}:
      Some{Pick{At{n}, Preset{i}}}
    case Unlimited{}:
      Some{Pick{Unlimited{}, Preset{i}}}

def last(+d: B.Dim, ps: List<&2, Lims>, +i: Nat, acc: Maybe<&2, Pick>) -> Maybe<&2, Pick>:
  match ps:
    case Nil{}:
      acc
    case Con{h, t}:
      last(d, t, 1n+i, last.take(get(d, h), i, acc))

def on.table(v: Val) -> Pick:
  match v:
    case Unset{}:
      Pick{Unlimited{}, UntilFinished{}}
    case At{n}:
      Pick{At{n}, LimitsProfile{}}
    case Unlimited{}:
      Pick{Unlimited{}, UntilFinished{}}

def on.profile(v: Val, table: Val) -> Pick:
  match v:
    case Unset{}:
      on.table(table)
    case At{n}:
      Pick{At{n}, Profile{}}
    case Unlimited{}:
      Pick{Unlimited{}, Profile{}}

def unset(t: Toggle, own: Val, table: Val) -> Pick:
  match t:
    case Off{}:
      Pick{Unlimited{}, UntilFinished{}}
    case On{}:
      on.profile(own, table)

def by_preset(m: Maybe<&2, Pick>, t: Toggle, own: Val, table: Val) -> Pick:
  match m:
    case None{}:
      unset(t, own, table)
    case Some{p}:
      p

def by_set(v: Val, +d: B.Dim, t: Toggle, ps: List<&2, Lims>, own: Lims, table: Lims) -> Pick:
  match v:
    case Unset{}:
      by_preset(last(d, ps, 0n, None{}), t, get(d, own), get(d, table))
    case At{n}:
      Pick{At{n}, Set{}}
    case Unlimited{}:
      Pick{Unlimited{}, Set{}}

def one(+d: B.Dim, t: Toggle, set: Lims, ps: List<&2, Lims>, own: Lims, table: Lims) -> Pick:
  by_set(get(d, set), d, t, ps, own, table)

def Pick.v(p: Pick) -> Val:
  match p:
    case Pick{v, s}:
      v

def Pick.src(p: Pick) -> Src:
  match p:
    case Pick{v, s}:
      s

def fill.done(+c: Pick, +k: Pick, +m: Pick, +n: Pick, +r: Pick) -> Filled:
  Filled{Lims{Pick.v(c), Pick.v(k), Pick.v(m), Pick.v(n), Pick.v(r)}, Srcs{Pick.src(c), Pick.src(k), Pick.src(m), Pick.src(n), Pick.src(r)}}

def fill.with(+t: Toggle, +set: Lims, +ps: List<&2, Lims>, +own: Lims, +table: Lims) -> Filled:
  fill.done(one(B.Cost{}, t, set, ps, own, table), one(B.Tok{}, t, set, ps, own, table), one(B.Time{}, t, set, ps, own, table), one(B.Calls{}, t, set, ps, own, table), one(B.Reqs{}, t, set, ps, own, table))

def fill(t: Toggle, k: Run, a: Auth, set: Lims, ps: List<&2, Lims>, own: Lims) -> Filled:
  fill.with(t, set, ps, own, profile(k, a))

def wraps.at(over: Bool, i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match over:
    case True{}:
      Some{i}
    case False{}:
      rest

def wraps.go(us: List<&2, Nat>, +line: Nat, +i: Nat) -> Maybe<&2, Nat>:
  match us:
    case Nil{}:
      None{}
    case Con{u, t}:
      wraps.at(Nat.is_le(line, u), i, wraps.go(t, line, 1n+i))

def plan_wraps(us: List<&2, Nat>, reserve: Nat) -> Maybe<&2, Nat>:
  wraps.go(us, Nat.sub(1000n, reserve), 0n)

type Win is Data:
  Win{label: String, used: Nat}

type Told is Data:
  Told{now: List<&2, Nat>, told: List<&2, String>}

def same.chr(p: U32, q: U32, rest: Bool) -> Bool:
  Bool.and(U32.is_eq(p, q), rest)

def same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, v}:
      False{}
    case SCon{x, u} SNil{}:
      False{}
    case SCon{Chr{p}, u} SCon{Chr{q}, v}:
      same.chr(p, q, same(u, v))

def has.or(hit: Bool, rest: Bool) -> Bool:
  match hit:
    case True{}:
      True{}
    case False{}:
      rest

def has(+s: String, ls: List<&2, String>) -> Bool:
  match ls:
    case Nil{}:
      False{}
    case Con{h, t}:
      has.or(same(s, h), has(s, t))

def notice.add(b: Bool, i: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      i <> rest
    case False{}:
      rest

def notice.now(ws: List<&2, Win>, +line: Nat, +i: Nat, +told: List<&2, String>) -> List<&2, Nat>:
  match ws:
    case Nil{}:
      Nil{}
    case Con{Win{+label, u}, t}:
      notice.add(Bool.and(Nat.is_le(line, u), Bool.not(has(label, told))), i, notice.now(t, line, 1n+i, told))

def notice.label(b: Bool, label: String, rest: List<&2, String>) -> List<&2, String>:
  match b:
    case True{}:
      label <> rest
    case False{}:
      rest

def notice.over(ws: List<&2, Win>, +line: Nat) -> List<&2, String>:
  match ws:
    case Nil{}:
      Nil{}
    case Con{Win{label, u}, t}:
      notice.label(Nat.is_le(line, u), label, notice.over(t, line))

def notice.labels(ws: List<&2, Win>) -> List<&2, String>:
  match ws:
    case Nil{}:
      Nil{}
    case Con{Win{label, u}, t}:
      label <> notice.labels(t)

def notice.keep(told: List<&2, String>, +ls: List<&2, String>) -> List<&2, String>:
  match told:
    case Nil{}:
      Nil{}
    case Con{+h, t}:
      notice.label(Bool.not(has(h, ls)), h, notice.keep(t, ls))

def notice.once(ls: List<&2, String>) -> List<&2, String>:
  match ls:
    case Nil{}:
      Nil{}
    case Con{+h, +t}:
      notice.label(Bool.not(has(h, t)), h, notice.once(t))

def notice.at(+ws: List<&2, Win>, +line: Nat, +told: List<&2, String>) -> Told:
  Told{notice.now(ws, line, 0n, told), notice.once(List.append(&2, String, notice.over(ws, line), notice.keep(told, notice.labels(ws))))}

def plan_notice(ws: List<&2, Win>, reserve: Nat, told: List<&2, String>) -> Told:
  notice.at(ws, Nat.sub(1000n, reserve), told)

def bound(v: Val, x: Nat) -> Nat:
  match v:
    case Unset{}:
      0n
    case At{n}:
      x
    case Unlimited{}:
      0n

def cap(v: Val) -> Nat:
  match v:
    case Unset{}:
      0n
    case At{n}:
      n
    case Unlimited{}:
      0n

def bounded(l: Lims, c: B.Ask) -> B.Ask:
  match l c:
    case Lims{lc, lk, lm, ln, lr} B.Ask{B.Amt{xc, xk, xn, xr}, m}:
      B.Ask{B.Amt{bound(lc, xc), bound(lk, xk), bound(ln, xn), bound(lr, xr)}, bound(lm, m)}

def caps(l: Lims) -> B.Amt:
  match l:
    case Lims{lc, lk, lm, ln, lr}:
      B.Amt{cap(lc), cap(lk), cap(ln), cap(lr)}

def floor(+l: Lims, c: B.Ask, keep: B.Ask) -> Maybe<&2, B.Dim>:
  B.lack(B.need(B.Work{}, B.Ask{B.zero(), 0n}, bounded(l, keep), bounded(l, c)), caps(l), 0n, cap(Lims.ms(l)))

def hold.amt(h: B.Hold) -> B.Amt:
  match h:
    case B.Hold{id, x}:
      x

def holding(hs: List<&2, B.Hold>) -> B.Amt:
  match hs:
    case Nil{}:
      B.zero()
    case Con{h, t}:
      B.add4(hold.amt(h), holding(t))

def renew.dim(v: Val, f: Nat, used: Nat) -> Nat:
  match v:
    case Unset{}:
      f
    case At{n}:
      Nat.sub(n, used)
    case Unlimited{}:
      f

def renew.until(v: Val, now: Nat, u: Nat) -> Nat:
  match v:
    case Unset{}:
      u
    case At{m}:
      Nat.add(now, m)
    case Unlimited{}:
      u

def renew.free(l: Lims, f: B.Amt, used: B.Amt) -> B.Amt:
  match l f used:
    case Lims{lc, lk, lm, ln, lr} B.Amt{fc, fk, fn, fr} B.Amt{uc, uk, un, ur}:
      B.Amt{renew.dim(lc, fc, uc), renew.dim(lk, fk, uk), renew.dim(ln, fn, un), renew.dim(lr, fr, ur)}

def renew(+l: Lims, mark: B.Amt, now: Nat, a: B.Acct) -> B.Acct:
  match a:
    case B.Acct{f, +sp, +le, o, +hs, u}:
      B.Acct{renew.free(l, f, B.add4(B.sub4(sp, mark), B.add4(holding(hs), le))), sp, le, o, hs, renew.until(Lims.ms(l), now, u)}

type Key is Data:
  KCost{}
  KTok{}
  KTime{}
  KCalls{}
  KReqs{}

type KV is Data:
  KV{key: Key, value: String}

type Prefix is Data:
  Read{presets: List<&2, Nat>, pairs: List<&2, KV>, rest: String}
  Refused{word: String}

def fold.space(wide: Bool, c: Char) -> Char:
  match wide:
    case True{}:
      ' '
    case False{}:
      c

def fold.in(form: Bool, +x: U32, c: Char) -> Char:
  match form:
    case True{}:
      Chr{U32.sub(x, 65248)}
    case False{}:
      fold.space(U32.is_eq(x, 12288), c)

def fold(c: Char) -> Char:
  match c:
    case Chr{+x}:
      fold.in(Bool.and(U32.is_le(65281, x), U32.is_le(x, 65374)), x, Chr{x})

def code.of(c: Char) -> Nat:
  match c:
    case Chr{x}:
      U32.to_nat(x)

def code(c: Char) -> Nat:
  code.of(fold(c))

def is_space.n(+n: Nat) -> Bool:
  Bool.or(Nat.is_eq(n, 32n), Bool.or(Nat.is_eq(n, 9n), Bool.or(Nat.is_eq(n, 10n), Nat.is_eq(n, 13n))))

def is_space(c: Char) -> Bool:
  is_space.n(code(c))

type Cut is Data:
  Cut{a: String, b: String}

def word.cons(c: Char, p: Cut) -> Cut:
  match p:
    case Cut{w, r}:
      Cut{SCon{c, w}, r}

def word.at(sp: Bool, c: Char, t: String, after: Cut) -> Cut:
  match sp:
    case True{}:
      Cut{SNil{}, SCon{c, t}}
    case False{}:
      word.cons(c, after)

def word(s: String) -> Cut:
  match s:
    case SNil{}:
      Cut{SNil{}, SNil{}}
    case SCon{+c, +t}:
      word.at(is_space(c), c, t, word(t))

def folded(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      SCon{fold(c), folded(t)}

def decimal.at(comma: Bool, c: Char) -> Char:
  match comma:
    case True{}:
      '.'
    case False{}:
      fold(c)

def decimal(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      SCon{decimal.at(Nat.is_eq(code(c), 44n), c), decimal(t)}

def named.at(hit: Bool, i: Nat, after: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{i}
    case False{}:
      after

def named(+w: String, ns: List<&2, String>, +i: Nat) -> Maybe<&2, Nat>:
  match ns:
    case Nil{}:
      None{}
    case Con{n, t}:
      named.at(same(w, n), i, named(w, t, 1n+i))

def key.is(hit: Bool, k: Key, rest: Maybe<&2, Key>) -> Maybe<&2, Key>:
  match hit:
    case True{}:
      Some{k}
    case False{}:
      rest

def key(+k: String) -> Maybe<&2, Key>:
  key.is(same(k, "cost"), KCost{}, key.is(same(k, "tokens"), KTok{}, key.is(same(k, "time"), KTime{}, key.is(same(k, "calls"), KCalls{}, key.is(same(k, "requests"), KReqs{}, None{})))))

def split.cons(c: Char, m: Maybe<&2, Cut>) -> Maybe<&2, Cut>:
  match m:
    case None{}:
      None{}
    case Some{Cut{a, b}}:
      Some{Cut{SCon{c, a}, b}}

def split.at(eq: Bool, c: Char, t: String, after: Maybe<&2, Cut>) -> Maybe<&2, Cut>:
  match eq:
    case True{}:
      Some{Cut{SNil{}, t}}
    case False{}:
      split.cons(c, after)

def split(s: String) -> Maybe<&2, Cut>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      split.at(Nat.is_eq(code(c), 61n), c, t, split(t))

def key_is(a: Key, b: Key) -> Bool:
  match a b:
    case KCost{} KCost{}:
      True{}
    case KTok{} KTok{}:
      True{}
    case KTime{} KTime{}:
      True{}
    case KCalls{} KCalls{}:
      True{}
    case KReqs{} KReqs{}:
      True{}
    case _ _:
      False{}

def pair.key(p: KV) -> Key:
  match p:
    case KV{k, v}:
      k

def given(+k: Key, ps: List<&2, KV>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case Con{p, t}:
      Bool.or(key_is(pair.key(p), k), given(k, t))

type Wd is Data:
  WPreset{i: Nat}
  WPair{p: KV}
  WBad{}
  WEnd{}

def pair.at(bad: Bool, k: Key, v: String) -> Wd:
  match bad:
    case True{}:
      WBad{}
    case False{}:
      WPair{KV{k, decimal(v)}}

def pair(+k: Key, +v: String, ps: List<&2, KV>) -> Wd:
  pair.at(Bool.or(String.is_empty(v), given(k, ps)), k, v)

def word_kv.key(m: Maybe<&2, Key>, v: String, ps: List<&2, KV>) -> Wd:
  match m:
    case None{}:
      WEnd{}
    case Some{k}:
      pair(k, v, ps)

def word_kv(m: Maybe<&2, Cut>, ps: List<&2, KV>) -> Wd:
  match m:
    case None{}:
      WEnd{}
    case Some{Cut{k, v}}:
      word_kv.key(key(folded(k)), v, ps)

def classify.at(m: Maybe<&2, Nat>, w: String, ps: List<&2, KV>) -> Wd:
  match m:
    case Some{i}:
      WPreset{i}
    case None{}:
      word_kv(split(w), ps)

def classify(+w: String, ns: List<&2, String>, ps: List<&2, KV>) -> Wd:
  classify.at(named(folded(w), ns, 0n), w, ps)

type Closed is Data:
  Next{ks: List<&2, Nat>, ps: List<&2, KV>}
  Stop{p: Prefix}

def close.on(x: Wd, w: String, at: String, ks: List<&2, Nat>, ps: List<&2, KV>) -> Closed:
  match x:
    case WPreset{i}:
      Next{List.append(&2, Nat, ks, [i]), ps}
    case WPair{p}:
      Next{ks, List.append(&2, KV, ps, [p])}
    case WBad{}:
      Stop{Refused{w}}
    case WEnd{}:
      Stop{Read{ks, ps, at}}

def close.word(c: Cut, at: String, ns: List<&2, String>, ks: List<&2, Nat>, +ps: List<&2, KV>) -> Closed:
  match c:
    case Cut{+w, r}:
      close.on(classify(w, ns, ps), w, at, ks, ps)

def close(+at: String, ns: List<&2, String>, ks: List<&2, Nat>, ps: List<&2, KV>) -> Closed:
  close.word(word(at), at, ns, ks, ps)

type St is Data:
  Gap{ks: List<&2, Nat>, ps: List<&2, KV>}
  In{at: String, ks: List<&2, Nat>, ps: List<&2, KV>}
  Fin{p: Prefix}

def step.next(c: Closed) -> St:
  match c:
    case Next{ks, ps}:
      Gap{ks, ps}
    case Stop{p}:
      Fin{p}

def step.gap(sp: Bool, here: String, ks: List<&2, Nat>, ps: List<&2, KV>) -> St:
  match sp:
    case True{}:
      Gap{ks, ps}
    case False{}:
      In{here, ks, ps}

def step.in(sp: Bool, at: String, ns: List<&2, String>, ks: List<&2, Nat>, ps: List<&2, KV>) -> St:
  match sp:
    case True{}:
      step.next(close(at, ns, ks, ps))
    case False{}:
      In{at, ks, ps}

def step(st: St, +c: Char, here: String, ns: List<&2, String>) -> St:
  match st:
    case Gap{ks, ps}:
      step.gap(is_space(c), here, ks, ps)
    case In{at, ks, ps}:
      step.in(is_space(c), at, ns, ks, ps)
    case Fin{p}:
      Fin{p}

def ended.closed(c: Closed) -> Prefix:
  match c:
    case Next{ks, ps}:
      Read{ks, ps, ""}
    case Stop{p}:
      p

def ended(st: St, ns: List<&2, String>) -> Prefix:
  match st:
    case Gap{ks, ps}:
      Read{ks, ps, ""}
    case In{at, ks, ps}:
      ended.closed(close(at, ns, ks, ps))
    case Fin{p}:
      p

def go(s: String, st: St, +ns: List<&2, String>) -> Prefix:
  match s:
    case SNil{}:
      ended(st, ns)
    case SCon{+c, +t}:
      go(t, step(st, c, SCon{c, t}, ns), ns)

def words(s: String, ns: List<&2, String>) -> Prefix:
  go(s, Gap{Nil{}, Nil{}}, ns)

def prefix.at(b: Bool, r: String, ns: List<&2, String>, s: String) -> Prefix:
  match b:
    case True{}:
      words(r, ns)
    case False{}:
      Read{Nil{}, Nil{}, s}

def prefix.word(p: Cut, ns: List<&2, String>, s: String) -> Prefix:
  match p:
    case Cut{w, r}:
      prefix.at(same(folded(w), "/b"), r, ns, s)

def prefix(+s: String, ns: List<&2, String>) -> Prefix:
  prefix.word(word(s), ns, s)
