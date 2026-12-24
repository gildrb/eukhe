import Base
import ../../bend/agent_tree.bend as T
import ../../bend/agent_crown.bend as A
import ./agent_tree.bend as S

def tree_of(c: A.Crown) -> T.Node:
  match c:
    case A.Crown{t, hs}:
      t

def helps_of(c: A.Crown) -> List<&2, A.Help>:
  match c:
    case A.Crown{t, hs}:
      hs

def is_running_help(h: A.Help) -> Bool:
  match h:
    case A.Help{p, st, lim, sp, dl}:
      T.running(st)

def count(hs: List<&2, A.Help>) -> Nat:
  match hs:
    case Nil{}:
      0n
    case Con{h, rest}:
      Nat.add(1n, count(rest))

def helps_spent(hs: List<&2, A.Help>) -> Nat:
  match hs:
    case Nil{}:
      0n
    case Con{h, rest}:
      match h:
        case A.Help{p, st, lim, sp, dl}:
          Nat.add(sp, helps_spent(rest))

def nth(hs: List<&2, A.Help>, k: Nat) -> Maybe<&2, A.Help>:
  match hs:
    case Nil{}:
      None{}
    case Con{h, rest}:
      match k:
        case 0n:
          Some{h}
        case 1n+j:
          nth(rest, j)

def set(hs: List<&2, A.Help>, k: Nat, x: A.Help) -> List<&2, A.Help>:
  match hs:
    case Nil{}:
      []
    case Con{h, rest}:
      match k:
        case 0n:
          x <> rest
        case 1n+j:
          h <> set(rest, j, x)

def dir_is(x: T.Dir, y: T.Dir) -> Bool:
  match x y:
    case T.GoL{} T.GoL{}:
      True{}
    case T.GoL{} T.GoR{}:
      False{}
    case T.GoR{} T.GoL{}:
      False{}
    case T.GoR{} T.GoR{}:
      True{}

def path_is(a: List<&2, T.Dir>, b: List<&2, T.Dir>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, yt}:
      False{}
    case Con{x, xt} Nil{}:
      False{}
    case Con{x, xt} Con{y, yt}:
      Bool.and(dir_is(x, y), path_is(xt, yt))

def charge_st(st: T.Status, lim: T.Lim, sp: Nat) -> Nat:
  match st:
    case T.Running{}:
      match lim:
        case T.Unlimited{}:
          0n
        case T.Value{n}:
          n
    case T.Finished{}:
      sp
    case T.Failed{}:
      sp
    case T.Cancelled{}:
      sp

def raise_info(i: T.Info, n: Nat) -> T.Info:
  match i:
    case T.Info{st, s, lim, sp, dl, q}:
      T.Info{st, s, lim, Nat.add(sp, n), dl, q}

def lower_info(i: T.Info, n: Nat) -> T.Info:
  match i:
    case T.Info{st, s, lim, sp, dl, q}:
      T.Info{st, s, lim, Nat.sub(sp, n), dl, q}

def raise_root(t: T.Node, n: Nat) -> T.Node:
  match t:
    case T.Leaf{i}:
      T.Leaf{raise_info(i, n)}
    case T.Split{i, own, l, r}:
      T.Split{raise_info(i, n), own, l, r}

def lower_root(t: T.Node, n: Nat) -> T.Node:
  match t:
    case T.Leaf{i}:
      T.Leaf{lower_info(i, n)}
    case T.Split{i, own, l, r}:
      T.Split{lower_info(i, n), own, l, r}

def bump(p: List<&2, T.Dir>, t: T.Node, n: Nat) -> T.Node:
  match p:
    case Nil{}:
      raise_root(t, n)
    case Con{d, rest}:
      match d:
        case T.GoL{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, bump(rest, l, n), r}
        case T.GoR{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, l, bump(rest, r, n)}

def unbump(p: List<&2, T.Dir>, t: T.Node, n: Nat) -> T.Node:
  match p:
    case Nil{}:
      lower_root(t, n)
    case Con{d, rest}:
      match d:
        case T.GoL{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, unbump(rest, l, n), r}
        case T.GoR{}:
          match t:
            case T.Leaf{i}:
              T.Leaf{i}
            case T.Split{i, own, l, r}:
              T.Split{i, own, l, unbump(rest, r, n)}

def view_of(t: T.Node, hs: List<&2, A.Help>) -> T.Node:
  match hs:
    case Nil{}:
      t
    case Con{h, rest}:
      match h:
        case A.Help{p, st, lim, sp, dl}:
          bump(p, view_of(t, rest), charge_st(st, lim, sp))

def unview_of(t: T.Node, hs: List<&2, A.Help>) -> T.Node:
  match hs:
    case Nil{}:
      t
    case Con{h, rest}:
      match h:
        case A.Help{p, st, lim, sp, dl}:
          unbump(p, unview_of(t, rest), charge_st(st, lim, sp))

def view(c: A.Crown) -> T.Node:
  match c:
    case A.Crown{t, hs}:
      view_of(t, hs)

def bounds(b: T.Bounds, c: A.Crown) -> T.Bounds:
  match b:
    case T.Bounds{d, n, m}:
      T.Bounds{d, Nat.sub(n, count(helps_of(c))), m}

def runs_at(m: Maybe<&2, T.Node>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{n}:
      S.is_running(n)

def placed_in(+t: T.Node, hs: List<&2, A.Help>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, rest}:
      match h:
        case A.Help{p, st, lim, sp, dl}:
          Bool.and(Bool.or(Bool.not(T.running(st)), runs_at(S.node_at(p, t))), placed_in(t, rest))

def helps_placed(c: A.Crown) -> Bool:
  match c:
    case A.Crown{+t, hs}:
      placed_in(t, hs)

def none_run_at(+p: List<&2, T.Dir>, hs: List<&2, A.Help>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, rest}:
      match h:
        case A.Help{q, st, lim, sp, dl}:
          Bool.and(Bool.or(Bool.not(path_is(q, p)), Bool.not(T.running(st))), none_run_at(p, rest))

def crown_spent(c: A.Crown) -> Nat:
  match c:
    case A.Crown{t, hs}:
      Nat.add(S.spent_all(t), helps_spent(hs))

def crown_nodes(c: A.Crown) -> Nat:
  match c:
    case A.Crown{t, hs}:
      Nat.add(S.nodes(t), count(hs))
