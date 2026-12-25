import Base
import ../../bend/tree.bend as Tr

def key(e: Tr.Ent) -> Nat:
  match e:
    case Tr.Ent{k, p, v}:
      k

def parent(e: Tr.Ent) -> Nat:
  match e:
    case Tr.Ent{k, p, v}:
      p

def value(e: Tr.Ent) -> Nat:
  match e:
    case Tr.Ent{k, p, v}:
      v

def get.pick(hit: Bool, e: Tr.Ent, m: Maybe<&2, Tr.Ent>) -> Maybe<&2, Tr.Ent>:
  match hit:
    case True{}:
      Some{e}
    case False{}:
      m

def get(t: List<&2, Tr.Ent>, +x: Nat) -> Maybe<&2, Tr.Ent>:
  match t:
    case Nil{}:
      None{}
    case +e <> rest:
      get.pick(Nat.is_eq(key(e), x), e, get(rest, x))

def has(+t: List<&2, Tr.Ent>, +x: Nat) -> Bool:
  Maybe.is_some(&2, Tr.Ent, get(t, x))

def hangs(+t: List<&2, Tr.Ent>, +k: Nat, +p: Nat) -> Bool:
  Bool.and(Nat.is_lt(p, k), Bool.or(Nat.is_eq(p, 0n), has(t, p)))

def same(m: Maybe<&2, Tr.Ent>, +e: Tr.Ent) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+x}:
      Bool.and(Nat.is_eq(key(x), key(e)), Bool.and(Nat.is_eq(parent(x), parent(e)), Nat.is_eq(value(x), value(e))))

def first_above(+k: Nat, t: List<&2, Tr.Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case e <> rest:
      Nat.is_lt(k, key(e))

def ordered(t: List<&2, Tr.Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case +e <> +rest:
      Bool.and(first_above(key(e), rest), ordered(rest))

def hung(s: List<&2, Tr.Ent>, +t: List<&2, Tr.Ent>) -> Bool:
  match s:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(hangs(t, key(e), parent(e)), hung(rest, t))

def valid(+t: List<&2, Tr.Ent>) -> Bool:
  Bool.and(ordered(t), hung(t, t))

def keep.if(b: Bool, e: Tr.Ent, r: List<&2, Tr.Ent>) -> List<&2, Tr.Ent>:
  match b:
    case True{}:
      e <> r
    case False{}:
      r

def without(t: List<&2, Tr.Ent>, +x: Nat) -> List<&2, Tr.Ent>:
  match t:
    case Nil{}:
      Nil{}
    case +e <> rest:
      keep.if(Bool.not(Nat.is_eq(key(e), x)), e, without(rest, x))

def ins.first(+e: Tr.Ent, t: List<&2, Tr.Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case h <> rest:
      Nat.is_lt(key(e), key(h))

def ins(t: List<&2, Tr.Ent>, +e: Tr.Ent, before: Bool) -> List<&2, Tr.Ent>:
  match t:
    case Nil{}:
      [e]
    case +h <> +rest:
      match before:
        case True{}:
          e <> h <> rest
        case False{}:
          h <> ins(rest, e, ins.first(e, rest))

def put(t: List<&2, Tr.Ent>, +e: Tr.Ent) -> List<&2, Tr.Ent>:
  +w = without(t, key(e))
  ins(w, e, ins.first(e, w))

def below(f: Nat, +t: List<&2, Tr.Ent>, +x: Nat, hit: Bool, m: Maybe<&2, Tr.Ent>) -> Bool:
  match f:
    case 0n:
      hit
    case 1n+g:
      match hit:
        case True{}:
          True{}
        case False{}:
          match m:
            case None{}:
              False{}
            case Some{e}:
              match e:
                case Tr.Ent{k, p, v}:
                  match p:
                    case 0n:
                      False{}
                    case 1n++q:
                      below(g, t, x, Nat.is_eq(1n+q, x), get(t, 1n+q))

def gone(+t: List<&2, Tr.Ent>, +x: Nat, +y: Nat) -> Bool:
  below(y, t, x, Nat.is_eq(y, x), get(t, y))

def del.keep(s: List<&2, Tr.Ent>, +t: List<&2, Tr.Ent>, +x: Nat) -> List<&2, Tr.Ent>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> rest:
      keep.if(Bool.not(gone(t, x, key(e))), e, del.keep(rest, t, x))

def del(+t: List<&2, Tr.Ent>, x: Nat) -> List<&2, Tr.Ent>:
  match x:
    case 0n:
      t
    case 1n+q:
      del.keep(t, t, 1n+q)

def exact(+t: List<&2, Tr.Ent>, o: Tr.Op) -> List<&2, Tr.Ent>:
  match o:
    case Tr.Put{k, p, v}:
      put(t, Tr.Ent{k, p, v})
    case Tr.Del{x}:
      without(t, x)

def patch(ops: List<&2, Tr.Op>, t: List<&2, Tr.Ent>) -> List<&2, Tr.Ent>:
  match ops:
    case Nil{}:
      t
    case o <> rest:
      patch(rest, exact(t, o))

def apply.put(ok: Bool, +t: List<&2, Tr.Ent>, +e: Tr.Ent) -> List<&2, Tr.Ent>:
  match ok:
    case True{}:
      put(t, e)
    case False{}:
      t

def apply.keep(ok: Bool, t: List<&2, Tr.Ent>, n: List<&2, Tr.Ent>) -> List<&2, Tr.Ent>:
  match ok:
    case True{}:
      n
    case False{}:
      t

def apply(+t: List<&2, Tr.Ent>, r: Tr.Rec) -> List<&2, Tr.Ent>:
  match r:
    case Tr.Do{o}:
      match o:
        case Tr.Put{+k, +p, v}:
          apply.put(hangs(t, k, p), t, Tr.Ent{k, p, v})
        case Tr.Del{x}:
          del(t, x)
    case Tr.Rewind{ops}:
      +n = patch(ops, t)
      apply.keep(valid(n), t, n)

def go(rs: List<&2, Tr.Rec>, t: List<&2, Tr.Ent>) -> List<&2, Tr.Ent>:
  match rs:
    case Nil{}:
      t
    case r <> rest:
      go(rest, apply(t, r))

def replay(rs: List<&2, Tr.Rec>) -> List<&2, Tr.Ent>:
  go(rs, Nil{})

def op.if(b: Bool, o: Tr.Op, r: List<&2, Tr.Op>) -> List<&2, Tr.Op>:
  match b:
    case True{}:
      o <> r
    case False{}:
      r

def diff.dels(s: List<&2, Tr.Ent>, +b: List<&2, Tr.Ent>) -> List<&2, Tr.Op>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> rest:
      op.if(Bool.not(has(b, key(e))), Tr.Del{key(e)}, diff.dels(rest, b))

def diff.puts(+a: List<&2, Tr.Ent>, s: List<&2, Tr.Ent>) -> List<&2, Tr.Op>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> rest:
      op.if(Bool.not(same(get(a, key(e)), e)), Tr.Put{key(e), parent(e), value(e)}, diff.puts(a, rest))

def diff(+a: List<&2, Tr.Ent>, +b: List<&2, Tr.Ent>) -> List<&2, Tr.Op>:
  List.append(&2, Tr.Op, diff.dels(a, b), diff.puts(a, b))

def took(ok: Bool) -> Tr.Ans:
  match ok:
    case True{}:
      Tr.Took{}
    case False{}:
      Tr.Kept{}

def key.if(b: Bool, k: Nat, r: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      k <> r
    case False{}:
      r

def lost(s: List<&2, Tr.Ent>, +b: List<&2, Tr.Ent>) -> List<&2, Nat>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> rest:
      key.if(Bool.not(has(b, key(e))), key(e), lost(rest, b))

def answer(+t: List<&2, Tr.Ent>, r: Tr.Rec) -> Tr.Ans:
  match r:
    case Tr.Do{o}:
      match o:
        case Tr.Put{+k, +p, v}:
          took(hangs(t, k, p))
        case Tr.Del{x}:
          match x:
            case 0n:
              Tr.Kept{}
            case 1n+q:
              Tr.Cut{lost(t, del(t, 1n+q))}
    case Tr.Rewind{ops}:
      took(valid(patch(ops, t)))

def effect(held: Bool, k: Nat) -> Tr.Eff:
  match held:
    case True{}:
      Tr.Restore{k}
    case False{}:
      Tr.Start{k}

def effects(ops: List<&2, Tr.Op>, +t: List<&2, Tr.Ent>) -> List<&2, Tr.Eff>:
  match ops:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Tr.Del{k}:
          Tr.Stop{k} <> effects(rest, t)
        case Tr.Put{+k, p, v}:
          effect(has(t, k), k) <> effects(rest, t)
