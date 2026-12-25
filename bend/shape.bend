import Base
import ./text_pat.bend as TP

type Rg is Data:
  Rg{lo: U32, hi: U32}

type Chars is Data:
  Codes{rs: List<&2, Rg>}
  Space{}

type Cls is Data:
  Cls{set: Chars, neg: Bool, fold: Bool}

type Piece is Data:
  Lit{s: String}
  Fold{s: String}
  Run{c: Cls, min: Nat, max: Maybe<&2, Nat>}
  Cap{ps: List<&2, Piece>}
  Opt{ps: List<&2, Piece>}
  Alt{a: List<&2, Piece>, b: List<&2, Piece>}
  Many{ps: List<&2, Piece>, min: Nat}
  Ahead{ps: List<&2, Piece>, neg: Bool}
  Same{k: Nat}
  Bound{}
  Begin{}
  End{}

type Start is Data:
  AtStart{}
  Anywhere{}

type Shape is Data:
  Shape{start: Start, ps: List<&2, Piece>, ends: Bool}

type Got is Data:
  Got{at: Nat, to: Nat, from: String}

type St is Data:
  St{pos: Nat, left: Nat, word: Bool, rest: String, caps: List<&2, Maybe<&2, Got>>}

type Mode is Data:
  All{}
  First{ends: Bool}

type Fit is Data:
  Fit{at: Nat, to: Nat, caps: List<&2, Maybe<&2, String>>}

type Hit is Data:
  Hit{r: St, at: Nat}

type Found is Data:
  Found{i: Nat, fit: Fit}

def in_range(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def in_rgs.go(rs: List<&2, Rg>, hit: Bool, +x: U32) -> Bool:
  match rs:
    case Nil{}:
      hit
    case r <> t:
      match r:
        case Rg{lo, hi}:
          match hit:
            case True{}:
              True{}
            case False{}:
              in_rgs.go(t, in_range(x, lo, hi), x)

def in_rgs(rs: List<&2, Rg>, +x: U32) -> Bool:
  in_rgs.go(rs, False{}, x)

def in_set(st: Chars, +c: Char) -> Bool:
  match st:
    case Codes{rs}:
      in_rgs(rs, Char.to_u32(c))
    case Space{}:
      TP.is_ws(c)

def swap.at(+x: U32, up: Bool, low: Bool) -> Char:
  match up low:
    case True{} _:
      Chr{U32.add(x, 32)}
    case False{} True{}:
      Chr{U32.sub(x, 32)}
    case False{} False{}:
      Chr{x}

def swap(c: Char) -> Char:
  match c:
    case Chr{+x}:
      swap.at(x, in_range(x, 65, 90), in_range(x, 97, 122))

def is_in.fold(fold: Bool, st: Chars, c: Char) -> Bool:
  match fold:
    case True{}:
      in_set(st, swap(c))
    case False{}:
      False{}

def is_in(k: Cls, +c: Char) -> Bool:
  match k:
    case Cls{+st, neg, fold}:
      Bool.xor(neg, Bool.or(in_set(st, c), is_in.fold(fold, st, c)))

def is_word(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(in_range(x, 97, 122), Bool.or(in_range(x, 65, 90), Bool.or(in_range(x, 48, 57), U32.is_eq(x, 95))))

def low.at(+x: U32, up: Bool) -> Char:
  match up:
    case True{}:
      Chr{U32.add(x, 32)}
    case False{}:
      Chr{x}

def low(c: Char) -> Char:
  match c:
    case Chr{+x}:
      low.at(x, in_range(x, 65, 90))

def next_word(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{x, t}:
      is_word(x)

def pred(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+m:
      m

def keep(b: Bool, s: St) -> Maybe<&2, St>:
  match b:
    case True{}:
      Some{s}
    case False{}:
      None{}

def m2l(m: Maybe<&2, St>) -> List<&2, St>:
  match m:
    case None{}:
      Nil{}
    case Some{s}:
      [s]

def lit.same(fold: Bool, +x: Char, +y: Char) -> Bool:
  match fold:
    case True{}:
      Char.is_eq(low(x), low(y))
    case False{}:
      Char.is_eq(x, y)

def lit.go(u: String, +fold: Bool, ok: Bool, rest: String, +pos: Nat, +left: Nat, word: Bool, caps: List<&2, Maybe<&2, Got>>) -> Maybe<&2, St>:
  match u:
    case SNil{}:
      keep(ok, St{pos, left, word, rest, caps})
    case SCon{+y, v}:
      match ok:
        case True{}:
          match rest:
            case SNil{}:
              None{}
            case SCon{+x, t}:
              lit.go(v, fold, lit.same(fold, x, y), t, 1n+pos, pred(left), is_word(x), caps)
        case False{}:
          None{}

def lit(u: String, fold: Bool, s: St) -> Maybe<&2, St>:
  match s:
    case St{pos, left, word, rest, caps}:
      lit.go(u, fold, True{}, rest, pos, left, word, caps)

def same.go(n: Nat, from: String, ok: Bool, rest: String, +pos: Nat, +left: Nat, word: Bool, caps: List<&2, Maybe<&2, Got>>) -> Maybe<&2, St>:
  match n:
    case 0n:
      keep(ok, St{pos, left, word, rest, caps})
    case 1n+m:
      match from:
        case SNil{}:
          keep(ok, St{pos, left, word, rest, caps})
        case SCon{+y, f}:
          match ok:
            case True{}:
              match rest:
                case SNil{}:
                  None{}
                case SCon{+x, t}:
                  same.go(m, f, Char.is_eq(x, y), t, 1n+pos, pred(left), is_word(x), caps)
            case False{}:
              None{}

def same.got(g: Maybe<&2, Maybe<&2, Got>>, s: St) -> Maybe<&2, St>:
  match g:
    case None{}:
      None{}
    case Some{c}:
      match c:
        case None{}:
          None{}
        case Some{x}:
          match x:
            case Got{at, to, from}:
              match s:
                case St{pos, left, word, rest, caps}:
                  same.go(Nat.sub(to, at), from, True{}, rest, pos, left, word, caps)

def same(k: Nat, s: St) -> Maybe<&2, St>:
  match k:
    case 0n:
      None{}
    case 1n+j:
      match s:
        case St{pos, left, word, rest, +caps}:
          same.got(List.get(&2, Maybe<&2, Got>, caps, j), St{pos, left, word, rest, caps})

def run.push(need: Nat, s: St, acc: List<&2, St>) -> List<&2, St>:
  match need:
    case 0n:
      s <> acc
    case 1n+n:
      acc

def run.room(room: Maybe<&2, Nat>) -> Bool:
  match room:
    case None{}:
      True{}
    case Some{n}:
      match n:
        case 0n:
          False{}
        case 1n+m:
          True{}

def run.less(room: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match room:
    case None{}:
      None{}
    case Some{n}:
      match n:
        case 0n:
          Some{0n}
        case 1n+m:
          Some{m}

def or_else(b: Bool, k: Unit -> List<&2, St>, d: List<&2, St>) -> List<&2, St>:
  match b:
    case True{}:
      k(Unit{})
    case False{}:
      d

def run.go(rest: String, +c: Cls, +need: Nat, +room: Maybe<&2, Nat>, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, Got>>, acc: List<&2, St>) -> List<&2, St>:
  match rest:
    case SNil{}:
      run.push(need, St{pos, left, word, SNil{}, caps}, acc)
    case SCon{+x, +t}:
      +a = run.push(need, St{pos, left, word, SCon{x, t}, caps}, acc)
      or_else(Bool.and(run.room(room), is_in(c, x)), k => run.go(t, c, pred(need), run.less(room), 1n+pos, pred(left), is_word(x), caps, a), a)

def run(c: Cls, need: Nat, room: Maybe<&2, Nat>, s: St) -> List<&2, St>:
  match s:
    case St{pos, left, word, rest, caps}:
      run.go(rest, c, need, room, pos, left, word, caps, Nil{})

def bound(s: St) -> Maybe<&2, St>:
  match s:
    case St{pos, left, +word, +rest, caps}:
      keep(Bool.xor(word, next_word(rest)), St{pos, left, word, rest, caps})

def begin(s: St) -> Maybe<&2, St>:
  match s:
    case St{+pos, left, word, rest, caps}:
      keep(Nat.is_eq(pos, 0n), St{pos, left, word, rest, caps})

def end(s: St) -> Maybe<&2, St>:
  match s:
    case St{pos, left, word, +rest, caps}:
      keep(String.is_empty(rest), St{pos, left, word, rest, caps})

def zero(min: Nat, s: St) -> Maybe<&2, St>:
  match min:
    case 0n:
      Some{s}
    case 1n+m:
      None{}

def leaf(p: Piece, s: St) -> List<&2, St>:
  match p:
    case Lit{u}:
      m2l(lit(u, False{}, s))
    case Fold{u}:
      m2l(lit(u, True{}, s))
    case Run{c, need, room}:
      run(c, need, room, s)
    case Cap{ps}:
      Nil{}
    case Opt{ps}:
      Nil{}
    case Alt{a, b}:
      Nil{}
    case Many{ps, min}:
      Nil{}
    case Ahead{ps, neg}:
      Nil{}
    case Same{k}:
      m2l(same(k, s))
    case Bound{}:
      m2l(bound(s))
    case Begin{}:
      m2l(begin(s))
    case End{}:
      m2l(end(s))

def ncaps(ps: List<&2, Piece>) -> Nat:
  match ps:
    case Nil{}:
      0n
    case p <> t:
      match p:
        case Lit{u}:
          ncaps(t)
        case Fold{u}:
          ncaps(t)
        case Run{c, need, room}:
          ncaps(t)
        case Cap{i}:
          1n+Nat.add(ncaps(i), ncaps(t))
        case Opt{i}:
          Nat.add(ncaps(i), ncaps(t))
        case Alt{a, b}:
          Nat.add(Nat.add(ncaps(a), ncaps(b)), ncaps(t))
        case Many{i, min}:
          Nat.add(ncaps(i), ncaps(t))
        case Ahead{i, neg}:
          Nat.add(ncaps(i), ncaps(t))
        case Same{k}:
          ncaps(t)
        case Bound{}:
          ncaps(t)
        case Begin{}:
          ncaps(t)
        case End{}:
          ncaps(t)

def close(xs: List<&2, St>, +k: Nat, +at: Nat, +from: String) -> List<&2, St>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      match x:
        case St{+pos, left, word, rest, caps}:
          St{pos, left, word, rest, List.set(&2, Maybe<&2, Got>, caps, k, Some{Got{at, pos, from}})} <> close(t, k, at, from)

def grew.if(b: Bool, x: St, t: List<&2, St>) -> List<&2, St>:
  match b:
    case True{}:
      x <> t
    case False{}:
      t

def grew(+l: Nat, xs: List<&2, St>) -> List<&2, St>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      match x:
        case St{pos, +left, word, rest, caps}:
          grew.if(Nat.is_lt(left, l), St{pos, left, word, rest, caps}, grew(l, t))

def place(s: St) -> Nat:
  match s:
    case St{pos, left, word, rest, caps}:
      pos

def remain(s: St) -> Nat:
  match s:
    case St{pos, left, word, rest, caps}:
      left

def after(s: St) -> String:
  match s:
    case St{pos, left, word, rest, caps}:
      rest

def ahead.if(neg: Bool, xs: List<&2, St>, s: St) -> List<&2, St>:
  m2l(keep(Bool.xor(neg, Bool.not(List.is_empty(&2, St, xs))), s))

def go(f: Nat, ps: List<&2, Piece>, L: List<&2, St>, +base: Nat) -> List<&2, St>:
  match f:
    case 0n:
      Nil{}
    case 1n++g:
      match ps:
        case Nil{}:
          L
        case p <> +t:
          match p:
            case Lit{+u}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Lit{u}, s), base), go(1n+g, Lit{u} <> t, rest, base))
            case Fold{+u}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Fold{u}, s), base), go(1n+g, Fold{u} <> t, rest, base))
            case Run{+c, +need, +room}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Run{c, need, room}, s), base), go(1n+g, Run{c, need, room} <> t, rest, base))
            case Cap{+i}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, close(go(1n+g, i, [s], 1n+base), base, place(s), after(s)), 1n+Nat.add(base, ncaps(i))), go(1n+g, Cap{i} <> t, rest, base))
            case Opt{+i}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, List.append(&2, St, go(1n+g, i, [s], base), [s]), Nat.add(base, ncaps(i))), go(1n+g, Opt{i} <> t, rest, base))
            case Alt{+a, +b}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, List.append(&2, St, go(1n+g, a, [s], base), go(1n+g, b, [s], Nat.add(base, ncaps(a)))), Nat.add(Nat.add(base, ncaps(a)), ncaps(b))), go(1n+g, Alt{a, b} <> t, rest, base))
            case Many{+i, +min}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, List.append(&2, St, go(g, [Many{i, pred(min)}], grew(remain(s), go(1n+g, i, [s], base)), base), m2l(zero(min, s))), Nat.add(base, ncaps(i))), go(1n+g, Many{i, min} <> t, rest, base))
            case Ahead{+i, +neg}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, ahead.if(neg, go(1n+g, i, [s], base), s), Nat.add(base, ncaps(i))), go(1n+g, Ahead{i, neg} <> t, rest, base))
            case Same{+k}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Same{k}, s), base), go(1n+g, Same{k} <> t, rest, base))
            case Bound{}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Bound{}, s), base), go(1n+g, Bound{} <> t, rest, base))
            case Begin{}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(Begin{}, s), base), go(1n+g, Begin{} <> t, rest, base))
            case End{}:
              match L:
                case Nil{}:
                  Nil{}
                case +s <> rest:
                  List.append(&2, St, go(1n+g, t, leaf(End{}, s), base), go(1n+g, End{} <> t, rest, base))

type W is Data:
  Want{s: St}
  Have{r: St}
  Nothing{}

def want(m: Maybe<&2, St>) -> W:
  match m:
    case None{}:
      Nothing{}
    case Some{s}:
      Want{s}

def prefer(x: Maybe<&2, St>, m: Maybe<&2, St>) -> W:
  match x:
    case None{}:
      want(m)
    case Some{r}:
      Have{r}

type Base is Data:
  BAt{n: Nat}
  BAfter{b: Base, ps: List<&2, Piece>}

def val(b: Base) -> Nat:
  match b:
    case BAt{n}:
      n
    case BAfter{c, ps}:
      Nat.add(val(c), ncaps(ps))

type Fr is Data:
  FEnd{}
  FSeq{ps: List<&2, Piece>, b: Base, k: Fr}
  FCap{n: Nat, at: Nat, from: String, k: Fr}
  FRound{ps: List<&2, Piece>, b: Base, l: Nat, k: Fr}

def push(ps: List<&2, Piece>, b: Base, K: Fr) -> Fr:
  match ps:
    case Nil{}:
      K
    case p <> t:
      FSeq{p <> t, b, K}

def many.next(+ps: List<&2, Piece>) -> List<&2, Piece>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> t:
      match p:
        case Many{i, min}:
          match min:
            case 0n:
              ps
            case 1n+k:
              Many{i, k} <> t
        case _:
          ps

def frames(+f: Nat, K: Fr, xs: List<&2, St>) -> List<&2, St>:
  match K:
    case FEnd{}:
      xs
    case FSeq{t, b, k}:
      frames(f, k, go(f, t, xs, val(b)))
    case FCap{n, at, from, k}:
      frames(f, k, close(xs, n, at, from))
    case FRound{ps, b, l, k}:
      frames(f, k, go(f, many.next(ps), grew(l, xs), val(b)))

def first_end.if(ends: Bool, empty: Bool, x: St, m: Maybe<&2, St>) -> Maybe<&2, St>:
  match ends empty:
    case False{} _:
      Some{x}
    case True{} True{}:
      Some{x}
    case True{} False{}:
      m

def first_end(+ends: Bool, xs: List<&2, St>) -> Maybe<&2, St>:
  match xs:
    case Nil{}:
      None{}
    case x <> t:
      match x:
        case St{pos, left, word, +rest, caps}:
          first_end.if(ends, String.is_empty(rest), St{pos, left, word, rest, caps}, first_end(ends, t))

def done(ends: Bool, s: St) -> Maybe<&2, St>:
  match ends:
    case False{}:
      Some{s}
    case True{}:
      end(s)

def out(w: W, ps: List<&2, Piece>, b: Base, K: Fr, ends: Bool) -> Maybe<&2, St>:
  match w:
    case Want{+s}:
      +f = {1n+remain(s) : Nat}
      first_end(ends, frames(f, K, go(f, ps, [s], val(b))))
    case Have{r}:
      Some{r}
    case Nothing{}:
      None{}

def run.step(c: Cls, max: Maybe<&2, Nat>, s: St) -> Maybe<&2, St>:
  match s:
    case St{pos, left, word, rest, caps}:
      match rest:
        case SNil{}:
          None{}
        case SCon{+x, t}:
          keep(Bool.and(run.room(max), is_in(c, x)), St{1n+pos, pred(left), is_word(x), t, caps})

def run.next(min: Nat, max: Maybe<&2, Nat>, c: Cls, t: List<&2, Piece>, ps: List<&2, Piece>) -> List<&2, Piece>:
  match min:
    case 0n:
      match max:
        case None{}:
          ps
        case Some{n}:
          Run{c, 0n, Some{pred(n)}} <> t
    case 1n+k:
      Run{c, k, run.less(max)} <> t

def moved(+l: Nat, s: St) -> Maybe<&2, St>:
  match s:
    case St{pos, +left, word, rest, caps}:
      keep(Nat.is_lt(left, l), St{pos, left, word, rest, caps})

def set(s: St, +k: Nat, at: Nat, from: String) -> St:
  match s:
    case St{+pos, left, word, rest, caps}:
      St{pos, left, word, rest, List.set(&2, Maybe<&2, Got>, caps, k, Some{Got{at, pos, from}})}

def ahead.at(neg: Bool, m: Maybe<&2, St>, s: St) -> Maybe<&2, St>:
  match m:
    case None{}:
      keep(neg, s)
    case Some{x}:
      keep(Bool.not(neg), s)

def seek(T: Nat, w: W, +ps: List<&2, Piece>, +b: Base, +K: Fr, +ends: Bool) -> Maybe<&2, St>:
  match T:
    case 0n:
      out(w, ps, b, K, ends)
    case 1n++st:
      match w:
        case Have{r}:
          Some{r}
        case Nothing{}:
          None{}
        case Want{+s}:
          match ps:
            case Nil{}:
              match K:
                case FEnd{}:
                  done(ends, s)
                case FSeq{t, c, k}:
                  seek(st, Want{s}, t, c, k, ends)
                case FCap{n, at, from, k}:
                  seek(st, Want{set(s, n, at, from)}, Nil{}, b, k, ends)
                case FRound{q, c, l, k}:
                  seek(st, want(moved(l, s)), many.next(q), c, k, ends)
            case q <> +t:
              match q:
                case Lit{u}:
                  seek(st, want(lit(u, False{}, s)), t, b, K, ends)
                case Fold{u}:
                  seek(st, want(lit(u, True{}, s)), t, b, K, ends)
                case Run{+c, +min, +max}:
                  seek(st, prefer(seek(st, want(run.step(c, max, s)), run.next(min, max, c, t, ps), b, K, ends), zero(min, s)), t, b, K, ends)
                case Cap{+i}:
                  +n = val(b)
                  seek(st, Want{s}, i, BAt{1n+n}, FCap{n, place(s), after(s), push(t, BAfter{BAt{1n+n}, i}, K)}, ends)
                case Opt{+i}:
                  +c = {BAfter{b, i} : Base}
                  seek(st, prefer(seek(st, Want{s}, i, b, push(t, c, K), ends), Some{s}), t, c, K, ends)
                case Alt{+a, +c}:
                  +d = {BAfter{b, a} : Base}
                  +K2 = {push(t, BAfter{d, c}, K) : Fr}
                  seek(st, prefer(seek(st, Want{s}, a, b, K2, ends), Some{s}), c, d, K2, ends)
                case Many{+i, min}:
                  seek(st, prefer(seek(st, Want{s}, i, b, FRound{ps, b, remain(s), K}, ends), zero(min, s)), t, BAfter{b, i}, K, ends)
                case Ahead{+i, neg}:
                  seek(st, want(ahead.at(neg, seek(st, Want{s}, i, b, FEnd{}, False{}), s)), t, BAfter{b, i}, K, ends)
                case Same{k}:
                  seek(st, want(same(k, s)), t, b, K, ends)
                case Bound{}:
                  seek(st, want(bound(s)), t, b, K, ends)
                case Begin{}:
                  seek(st, want(begin(s)), t, b, K, ends)
                case End{}:
                  seek(st, want(end(s)), t, b, K, ends)

def budget(s: St) -> Nat:
  Nat.mul(64n, 1n+remain(s))

def at(f: Nat, ps: List<&2, Piece>, ends: Bool, s: St) -> Maybe<&2, St>:
  first_end(ends, go(f, ps, [s], 0n))

def first_at(+ps: List<&2, Piece>, +ends: Bool, +s: St) -> Maybe<&2, St>:
  seek(budget(s), Want{s}, ps, BAt{0n}, FEnd{}, ends)

def none_caps(n: Nat) -> List<&2, Maybe<&2, Got>>:
  List.replicate(Maybe<&2, Got>, n, None{})

def got_text(g: Maybe<&2, Got>) -> Maybe<&2, String>:
  match g:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Got{at, to, from}:
          Some{String.take(from, Nat.sub(to, at))}

def texts(cs: List<&2, Maybe<&2, Got>>) -> List<&2, Maybe<&2, String>>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      got_text(c) <> texts(t)

def fit(p: Nat, r: St) -> Fit:
  match r:
    case St{pos, left, word, rest, caps}:
      Fit{p, pos, texts(caps)}

def find.try(r: Maybe<&2, St>, +p: Nat, more: Unit -> Maybe<&2, Hit>) -> Maybe<&2, Hit>:
  match r:
    case None{}:
      more(Unit{})
    case Some{x}:
      Some{Hit{x, p}}

def find.next(st: Start, more: Unit -> Maybe<&2, Hit>) -> Maybe<&2, Hit>:
  match st:
    case AtStart{}:
      None{}
    case Anywhere{}:
      more(Unit{})

def find.go(text: String, +f: Nat, +st: Start, +ps: List<&2, Piece>, +ends: Bool, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, Got>>) -> Maybe<&2, Hit>:
  match text:
    case SNil{}:
      find.try(at(f, ps, ends, St{pos, left, word, SNil{}, caps}), pos, k => None{})
    case SCon{+x, +t}:
      find.try(at(f, ps, ends, St{pos, left, word, SCon{x, t}, caps}), pos, k => find.next(st, j => find.go(t, f, st, ps, ends, 1n+pos, pred(left), is_word(x), caps)))

type At is Data:
  At{text: String, pos: Nat, left: Nat, word: Bool}

def find(f: Nat, sh: Shape, a: At) -> Maybe<&2, Hit>:
  match sh:
    case Shape{st, +ps, ends}:
      match a:
        case At{text, pos, left, word}:
          find.go(text, f, st, ps, ends, pos, left, word, none_caps(ncaps(ps)))

def first.find(text: String, +st: Start, +ps: List<&2, Piece>, +ends: Bool, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, Got>>) -> Maybe<&2, Hit>:
  match text:
    case SNil{}:
      find.try(first_at(ps, ends, St{pos, left, word, SNil{}, caps}), pos, k => None{})
    case SCon{+x, +t}:
      find.try(first_at(ps, ends, St{pos, left, word, SCon{x, t}, caps}), pos, k => find.next(st, j => first.find(t, st, ps, ends, 1n+pos, pred(left), is_word(x), caps)))

def first.hit(r: Maybe<&2, Hit>, +i: Nat, more: Unit -> Maybe<&2, Found>) -> Maybe<&2, Found>:
  match r:
    case None{}:
      more(Unit{})
    case Some{x}:
      match x:
        case Hit{s, p}:
          Some{Found{i, fit(p, s)}}

def first.shape(sh: Shape, text: String, n: Nat) -> Maybe<&2, Hit>:
  match sh:
    case Shape{st, +ps, ends}:
      first.find(text, st, ps, ends, 0n, n, False{}, none_caps(ncaps(ps)))

def first.go(shs: List<&2, Shape>, +text: String, +n: Nat, +i: Nat) -> Maybe<&2, Found>:
  match shs:
    case Nil{}:
      None{}
    case sh <> t:
      first.hit(first.shape(sh, text, n), i, k => first.go(t, text, n, 1n+i))

def first(shs: List<&2, Shape>, +text: String) -> Maybe<&2, Found>:
  first.go(shs, text, String.length(text), 0n)

def may(st: Start, +pos: Nat) -> Bool:
  match st:
    case AtStart{}:
      Nat.is_eq(pos, 0n)
    case Anywhere{}:
      True{}

def all.try(go: Bool, +ps: List<&2, Piece>, +ends: Bool, s: St) -> Maybe<&2, St>:
  match go:
    case True{}:
      first_at(ps, ends, s)
    case False{}:
      None{}

def all.skip(+p: Nat, r: St) -> Nat:
  match r:
    case St{pos, left, word, rest, caps}:
      pred(Nat.sub(pos, p))

def all.end(m: Maybe<&2, St>, +p: Nat) -> List<&2, Fit>:
  match m:
    case None{}:
      Nil{}
    case Some{r}:
      [fit(p, r)]

def all.here(m: Maybe<&2, St>, +p: Nat, skip: Nat, more: Nat -> List<&2, Fit>) -> List<&2, Fit>:
  match m:
    case None{}:
      more(pred(skip))
    case Some{+r}:
      fit(p, r) <> more(all.skip(p, r))

def all.go(text: String, +st: Start, +ps: List<&2, Piece>, +ends: Bool, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, Got>>, +skip: Nat) -> List<&2, Fit>:
  match text:
    case SNil{}:
      all.end(all.try(Bool.and(Nat.is_eq(skip, 0n), may(st, pos)), ps, ends, St{pos, left, word, SNil{}, caps}), pos)
    case SCon{+x, +t}:
      all.here(all.try(Bool.and(Nat.is_eq(skip, 0n), may(st, pos)), ps, ends, St{pos, left, word, SCon{x, t}, caps}), pos, skip, k => all.go(t, st, ps, ends, 1n+pos, pred(left), is_word(x), caps, k))

def all(sh: Shape, +text: String) -> List<&2, Fit>:
  match sh:
    case Shape{st, +ps, ends}:
      all.go(text, st, ps, ends, 0n, String.length(text), False{}, none_caps(ncaps(ps)), 0n)
