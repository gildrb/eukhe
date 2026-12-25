import Base
import ../../bend/agent_tree.bend as T

def b2n(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def counts(xs: List<&2, Bool>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      []
    case Con{x, t}:
      b2n(x) <> counts(t)

def addv(a: List<&2, Nat>, b: List<&2, Nat>) -> List<&2, Nat>:
  match a b:
    case Nil{} Nil{}:
      []
    case Nil{} Con{y, yt}:
      y <> yt
    case Con{x, xt} Nil{}:
      x <> xt
    case Con{x, xt} Con{y, yt}:
      Nat.add(x, y) <> addv(xt, yt)

def nats_eq(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, yt}:
      False{}
    case Con{x, xt} Nil{}:
      False{}
    case Con{x, xt} Con{y, yt}:
      Bool.and(Nat.is_eq(x, y), nats_eq(xt, yt))

def sum(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case Con{x, t}:
      Nat.add(x, sum(t))

def owns_some(xs: List<&2, Bool>) -> Bool:
  Bool.not(Nat.is_eq(sum(counts(xs)), 0n))

def same_lengths(+s: List<&2, Bool>, own: List<&2, Bool>, ls: List<&2, Bool>, rs: List<&2, Bool>) -> Bool:
  Bool.and(Nat.is_eq(List.length(&2, Bool, own), List.length(&2, Bool, s)), Bool.and(Nat.is_eq(List.length(&2, Bool, ls), List.length(&2, Bool, s)), Nat.is_eq(List.length(&2, Bool, rs), List.length(&2, Bool, s))))

def splits(+s: List<&2, Bool>, +own: List<&2, Bool>, +ls: List<&2, Bool>, +rs: List<&2, Bool>) -> Bool:
  Bool.and(same_lengths(s, own, ls, rs), nats_eq(addv(counts(own), addv(counts(ls), counts(rs))), counts(s)))

def has(n: Nat, l: T.Lim) -> Bool:
  match l:
    case T.Unlimited{}:
      True{}
    case T.Value{m}:
      Nat.is_le(n, m)

def lim_le(a: T.Lim, b: T.Lim) -> Bool:
  match a b:
    case T.Unlimited{} T.Unlimited{}:
      True{}
    case T.Unlimited{} T.Value{y}:
      False{}
    case T.Value{x} T.Unlimited{}:
      True{}
    case T.Value{x} T.Value{y}:
      Nat.is_le(x, y)

def minus(l: T.Lim, n: Nat) -> T.Lim:
  match l:
    case T.Unlimited{}:
      T.Unlimited{}
    case T.Value{m}:
      T.Value{Nat.sub(m, n)}

def minus_lim(a: T.Lim, b: T.Lim) -> T.Lim:
  match a b:
    case T.Unlimited{} T.Unlimited{}:
      T.Unlimited{}
    case T.Unlimited{} T.Value{y}:
      T.Unlimited{}
    case T.Value{x} T.Unlimited{}:
      T.Value{0n}
    case T.Value{x} T.Value{y}:
      T.Value{Nat.sub(x, y)}

def is_running(n: T.Node) -> Bool:
  T.running(T.st_of(T.info(n)))

def node_at(p: List<&2, T.Dir>, t: T.Node) -> Maybe<&2, T.Node>:
  match p:
    case Nil{}:
      Some{t}
    case Con{d, rest}:
      match d:
        case T.GoL{}:
          match t:
            case T.Leaf{i}:
              None{}
            case T.Split{i, own, l, r}:
              node_at(rest, l)
        case T.GoR{}:
          match t:
            case T.Leaf{i}:
              None{}
            case T.Split{i, own, l, r}:
              node_at(rest, r)

def put(p: List<&2, T.Dir>, t: T.Node, n: T.Node) -> T.Node:
  match p:
    case Nil{}:
      n
    case Con{d, rest}:
      match d:
        case T.GoL{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, put(rest, l, n), r}
        case T.GoR{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, l, put(rest, r, n)}

def length(p: List<&2, T.Dir>) -> Nat:
  match p:
    case Nil{}:
      0n
    case Con{d, t}:
      1n+length(t)

def quiet(t: T.Node) -> Bool:
  match t:
    case T.Leaf{i}:
      Bool.not(T.running(T.st_of(i)))
    case T.Split{i, own, l, r}:
      Bool.and(Bool.not(T.running(T.st_of(i))), Bool.and(quiet(l), quiet(r)))

def no_orphan(t: T.Node) -> Bool:
  match t:
    case T.Leaf{i}:
      True{}
    case T.Split{+i, own, +l, +r}:
      Bool.and(Bool.or(T.running(T.st_of(i)), Bool.and(quiet(l), quiet(r))), Bool.and(no_orphan(l), no_orphan(r)))

def is_finished(st: T.Status) -> Bool:
  match st:
    case T.Running{}:
      False{}
    case T.Finished{}:
      True{}
    case T.Failed{}:
      False{}
    case T.Cancelled{}:
      False{}

def done_settled(t: T.Node) -> Bool:
  match t:
    case T.Leaf{i}:
      True{}
    case T.Split{+i, own, +l, +r}:
      Bool.and(Bool.or(Bool.not(is_finished(T.st_of(i))), Bool.and(Bool.not(is_running(l)), Bool.not(is_running(r)))), Bool.and(done_settled(l), done_settled(r)))

def tile(t: T.Node) -> List<&2, Nat>:
  match t:
    case T.Leaf{i}:
      counts(T.scope_of(i))
    case T.Split{i, own, l, r}:
      addv(counts(own), addv(tile(l), tile(r)))

def spent_all(t: T.Node) -> Nat:
  match t:
    case T.Leaf{i}:
      T.spent_of(i)
    case T.Split{i, own, l, r}:
      Nat.add(T.spent_of(i), Nat.add(spent_all(l), spent_all(r)))

def held_if(run: Bool, lim: T.Lim, sp: Nat) -> T.Lim:
  match run:
    case True{}:
      lim
    case False{}:
      T.Value{sp}

def held(+c: T.Node) -> T.Lim:
  held_if(is_running(c), T.limit_of(T.info(c)), spent_all(c))

def room(t: T.Node) -> T.Lim:
  match t:
    case T.Leaf{+i}:
      minus(T.limit_of(i), T.spent_of(i))
    case T.Split{+i, own, +l, +r}:
      minus_lim(minus_lim(minus(T.limit_of(i), T.spent_of(i)), held(l)), held(r))

def deadlines_down(t: T.Node) -> Bool:
  match t:
    case T.Leaf{i}:
      True{}
    case T.Split{+i, own, +l, +r}:
      Bool.and(Bool.and(lim_le(T.deadline_of(T.info(l)), T.deadline_of(i)), lim_le(T.deadline_of(T.info(r)), T.deadline_of(i))), Bool.and(deadlines_down(l), deadlines_down(r)))

def up(l: T.Lim, now: Nat) -> Bool:
  match l:
    case T.Unlimited{}:
      False{}
    case T.Value{d}:
      Nat.is_le(d, now)

def none_late(t: T.Node, +now: Nat) -> Bool:
  match t:
    case T.Leaf{+i}:
      Bool.not(Bool.and(T.running(T.st_of(i)), up(T.deadline_of(i), now)))
    case T.Split{+i, own, l, r}:
      Bool.and(Bool.not(Bool.and(T.running(T.st_of(i)), up(T.deadline_of(i), now))), Bool.and(none_late(l, now), none_late(r, now)))

def depth(t: T.Node) -> Nat:
  match t:
    case T.Leaf{i}:
      0n
    case T.Split{i, own, l, r}:
      1n+Nat.max(depth(l), depth(r))

def nodes(t: T.Node) -> Nat:
  match t:
    case T.Leaf{i}:
      1n
    case T.Split{i, own, l, r}:
      Nat.add(nodes(l), 1n+nodes(r))

def restrict(a: List<&2, Maybe<&2, Nat>>, s: List<&2, Bool>) -> List<&2, Maybe<&2, Nat>>:
  match a:
    case Nil{}:
      []
    case Con{x, xt}:
      match s:
        case Nil{}:
          None{} <> restrict(xt, [])
        case Con{b, bt}:
          match b:
            case True{}:
              x <> restrict(xt, bt)
            case False{}:
              None{} <> restrict(xt, bt)

def writes(a: List<&2, Maybe<&2, Nat>>) -> List<&2, Bool>:
  match a:
    case Nil{}:
      []
    case Con{x, t}:
      Maybe.is_some(&2, Nat, x) <> writes(t)

def or_mask(a: List<&2, Bool>, b: List<&2, Bool>) -> List<&2, Bool>:
  match a b:
    case Nil{} Nil{}:
      []
    case Nil{} Con{y, yt}:
      y <> yt
    case Con{x, xt} Nil{}:
      x <> xt
    case Con{x, xt} Con{y, yt}:
      Bool.or(x, y) <> or_mask(xt, yt)

def disjoint(a: List<&2, Bool>, b: List<&2, Bool>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, yt}:
      True{}
    case Con{x, xt} Nil{}:
      True{}
    case Con{x, xt} Con{y, yt}:
      Bool.and(Bool.not(Bool.and(x, y)), disjoint(xt, yt))

def apply_seq(ps: List<&2, List<&2, Maybe<&2, Nat>>>, f: List<&2, Nat>) -> List<&2, Nat>:
  match ps:
    case Nil{}:
      f
    case Con{p, t}:
      apply_seq(t, T.apply(f, p))

def patches(t: T.Node) -> List<&2, List<&2, Maybe<&2, Nat>>>:
  match t:
    case T.Leaf{i}:
      [T.patch_of(i)]
    case T.Split{i, own, l, r}:
      List.append(&2, List<&2, Maybe<&2, Nat>>, patches(l), List.append(&2, List<&2, Maybe<&2, Nat>>, patches(r), [T.patch_of(i)]))

def within(a: List<&2, Maybe<&2, Nat>>, s: List<&2, Bool>) -> Bool:
  match a:
    case Nil{}:
      True{}
    case Con{x, xt}:
      match s:
        case Nil{}:
          Bool.and(Maybe.is_none(&2, Nat, x), within(xt, []))
        case Con{b, bt}:
          Bool.and(Bool.or(b, Maybe.is_none(&2, Nat, x)), within(xt, bt))

def tidy(t: T.Node) -> Bool:
  match t:
    case T.Leaf{+i}:
      within(T.patch_of(i), T.scope_of(i))
    case T.Split{+i, +own, +l, +r}:
      Bool.and(Bool.and(within(T.patch_of(i), T.scope_of(i)), splits(T.scope_of(i), own, T.scope_of(T.info(l)), T.scope_of(T.info(r)))), Bool.and(tidy(l), tidy(r)))
