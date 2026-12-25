import Base
import ../bend/agent_tree.bend as T
import ../bend/agent_crown.bend as C
import ../bend/ffi_agent_tree.bend as FAt
import ../bend/wire.bend as Wr
import ../spec/agents/agent_tree.bend as S
import ./base.bend as LawsBase

def landed(s: T.Step, t: T.Node) -> T.Node:
  match s:
    case T.Took{n}:
      n
    case T.Refused{why}:
      t

def took(s: T.Step) -> Bool:
  match s:
    case T.Took{n}:
      True{}
    case T.Refused{why}:
      False{}

def fields(+i: T.Info) -> T.Info:
  T.Info{T.st_of(i), T.scope_of(i), T.limit_of(i), T.spent_of(i), T.deadline_of(i), T.patch_of(i)}

def is_leaf(n: T.Node) -> Bool:
  match n:
    case T.Leaf{i}:
      True{}
    case T.Split{i, own, l, r}:
      False{}

type Check is Data:
  Check{ok: Bool, why: T.Refusal}

def first_failed(cs: List<&2, Check>) -> Maybe<&2, T.Refusal>:
  match cs:
    case Nil{}:
      None{}
    case Con{c, t}:
      match c:
        case Check{ok, why}:
          match ok:
            case True{}:
              first_failed(t)
            case False{}:
              Some{why}

def decided(m: Maybe<&2, T.Refusal>, n: T.Node) -> T.Step:
  match m:
    case None{}:
      T.Took{n}
    case Some{why}:
      T.Refused{why}

def info_with(i: T.Info, st: T.Status, lim: T.Lim, sp: Nat, p: List<&2, Maybe<&2, Nat>>) -> T.Info:
  match i:
    case T.Info{a, s, b, c, dl, q}:
      T.Info{st, s, lim, sp, dl, p}

def new_leaf(s: List<&2, Bool>, lim: T.Lim, dl: T.Lim) -> T.Node:
  T.Leaf{T.Info{T.Running{}, s, lim, 0n, dl, []}}

def split_checks(+b: T.Bounds, +t: T.Node, +d: Nat, +n: T.Node, +own: List<&2, Bool>, +ls: List<&2, Bool>, +rs: List<&2, Bool>, +hold: Nat) -> List<&2, Check>:
  [Check{S.is_running(n), T.NotRunning{}}, Check{is_leaf(n), T.NotLeaf{}}, Check{Nat.is_le(1n+d, T.bound_depth(b)), T.TooDeep{}}, Check{Nat.is_le(Nat.add(S.nodes(t), 2n), T.bound_nodes(b)), T.TooMany{}}, Check{Bool.and(S.splits(T.scope_of(T.info(n)), own, ls, rs), Bool.and(S.owns_some(ls), S.owns_some(rs))), T.BadScopes{}}, Check{S.has(Nat.add(hold, 2n), S.room(n)), T.NoBudget{}}]

def split_node(+b: T.Bounds, +n: T.Node, own: List<&2, Bool>, ls: List<&2, Bool>, rs: List<&2, Bool>, +hold: Nat) -> T.Node:
  +c = S.minus(S.room(n), hold)
  +dl = S.minus(T.deadline_of(T.info(n)), T.bound_margin(b))
  T.Split{T.info(n), own, new_leaf(ls, T.half_hi(c), dl), new_leaf(rs, T.half_lo(c), dl)}

def split_spec_at(m: Maybe<&2, T.Node>, +b: T.Bounds, +t: T.Node, +p: List<&2, T.Dir>, +own: List<&2, Bool>, +ls: List<&2, Bool>, +rs: List<&2, Bool>, +hold: Nat) -> T.Step:
  match m:
    case None{}:
      T.Refused{T.NoNode{}}
    case Some{+n}:
      decided(first_failed(split_checks(b, t, S.length(p), n, own, ls, rs, hold)), S.put(p, t, split_node(b, n, own, ls, rs, hold)))

def split_spec(+b: T.Bounds, +t: T.Node, +p: List<&2, T.Dir>, own: List<&2, Bool>, ls: List<&2, Bool>, rs: List<&2, Bool>, hold: Nat) -> T.Step:
  split_spec_at(S.node_at(p, t), b, t, p, own, ls, rs, hold)

def fair(+c: Nat, hi: T.Lim, lo: T.Lim) -> Bool:
  match hi lo:
    case T.Unlimited{} T.Unlimited{}:
      False{}
    case T.Unlimited{} T.Value{y}:
      False{}
    case T.Value{x} T.Unlimited{}:
      False{}
    case T.Value{+x} T.Value{+y}:
      Bool.and(Nat.is_eq(Nat.add(x, y), c), Bool.or(Nat.is_eq(x, y), Nat.is_eq(x, 1n+y)))

def is_unlimited(l: T.Lim) -> Bool:
  match l:
    case T.Unlimited{}:
      True{}
    case T.Value{n}:
      False{}

def settled_below(n: T.Node) -> Bool:
  match n:
    case T.Leaf{i}:
      True{}
    case T.Split{i, own, l, r}:
      Bool.and(Bool.not(S.is_running(l)), Bool.not(S.is_running(r)))
def finish_checks(+n: T.Node) -> List<&2, Check>:
  [Check{S.is_running(n), T.NotRunning{}}, Check{settled_below(n), T.Unsettled{}}]

def with_info(n: T.Node, j: T.Info) -> T.Node:
  match n:
    case T.Leaf{i}:
      T.Leaf{j}
    case T.Split{i, own, l, r}:
      T.Split{j, own, l, r}

def finish_spec_at(m: Maybe<&2, T.Node>, +t: T.Node, +p: List<&2, T.Dir>, q: List<&2, Maybe<&2, Nat>>) -> T.Step:
  match m:
    case None{}:
      T.Refused{T.NoNode{}}
    case Some{+n}:
      +i = T.info(n)
      decided(first_failed(finish_checks(n)), S.put(p, t, with_info(n, info_with(i, T.Finished{}, T.limit_of(i), T.spent_of(i), q))))

def finish_spec(+t: T.Node, +p: List<&2, T.Dir>, q: List<&2, Maybe<&2, Nat>>) -> T.Step:
  finish_spec_at(S.node_at(p, t), t, p, q)

def spend_spec_at(m: Maybe<&2, T.Node>, +t: T.Node, +p: List<&2, T.Dir>, +a: Nat) -> T.Step:
  match m:
    case None{}:
      T.Refused{T.NoNode{}}
    case Some{+n}:
      +i = T.info(n)
      decided(first_failed([Check{S.is_running(n), T.NotRunning{}}, Check{S.has(a, S.room(n)), T.NoBudget{}}]), S.put(p, t, with_info(n, info_with(i, T.st_of(i), T.limit_of(i), Nat.add(T.spent_of(i), a), T.patch_of(i)))))

def spend_spec(+t: T.Node, +p: List<&2, T.Dir>, a: Nat) -> T.Step:
  spend_spec_at(S.node_at(p, t), t, p, a)

def side_of(d: T.Dir, l: T.Node, r: T.Node) -> T.Node:
  match d:
    case T.GoL{}:
      l
    case T.GoR{}:
      r

def fc_status(st: T.Status) -> Bool:
  match st:
    case T.Running{}:
      False{}
    case T.Finished{}:
      False{}
    case T.Failed{}:
      True{}
    case T.Cancelled{}:
      True{}

def failed_or_cancelled_leaf(c: T.Node) -> Bool:
  match c:
    case T.Leaf{i}:
      fc_status(T.st_of(i))
    case T.Split{i, own, l, r}:
      False{}

def redone_with(c: T.Node, lim: T.Lim) -> T.Node:
  match c:
    case T.Leaf{+i}:
      T.Leaf{info_with(i, T.Running{}, lim, T.spent_of(i), T.patch_of(i))}
    case T.Split{i, own, l, r}:
      T.Split{i, own, l, r}

def redone_plus(c: T.Node, x: Nat) -> T.Node:
  match c:
    case T.Leaf{+i}:
      T.Leaf{info_with(i, T.Running{}, T.Value{Nat.add(T.spent_of(i), x)}, T.spent_of(i), T.patch_of(i))}
    case T.Split{i, own, l, r}:
      T.Split{i, own, l, r}

def regranted(room: T.Lim, c: T.Node, x: Nat) -> T.Node:
  match room:
    case T.Unlimited{}:
      redone_with(c, T.Unlimited{})
    case T.Value{m}:
      redone_plus(c, x)

def redo_node(d: T.Dir, n: T.Node, +x: Nat) -> Maybe<&2, T.Node>:
  match d:
    case T.GoL{}:
      match n:
        case T.Leaf{i}:
          None{}
        case T.Split{+i, +own, +l, +r}:
          Some{T.Split{i, own, regranted(S.room(T.Split{i, own, l, r}), l, x), r}}
    case T.GoR{}:
      match n:
        case T.Leaf{i}:
          None{}
        case T.Split{+i, +own, +l, +r}:
          Some{T.Split{i, own, l, regranted(S.room(T.Split{i, own, l, r}), r, x)}}

def redo_target(n: T.Node, d: T.Dir) -> Bool:
  match n:
    case T.Leaf{i}:
      False{}
    case T.Split{i, own, l, r}:
      failed_or_cancelled_leaf(side_of(d, l, r))

def redo_checks(+n: T.Node, +d: T.Dir, +x: Nat) -> List<&2, Check>:
  [Check{S.is_running(n), T.NotRunning{}}, Check{redo_target(n, d), T.NotRedoable{}}, Check{S.has(x, S.room(n)), T.NoBudget{}}]

def or_same(m: Maybe<&2, T.Node>, n: T.Node) -> T.Node:
  match m:
    case None{}:
      n
    case Some{k}:
      k

def redo_spec_at(m: Maybe<&2, T.Node>, +t: T.Node, +p: List<&2, T.Dir>, +d: T.Dir, +x: Nat) -> T.Step:
  match m:
    case None{}:
      T.Refused{T.NoNode{}}
    case Some{+n}:
      decided(first_failed(redo_checks(n, d, x)), S.put(p, t, or_same(redo_node(d, n, x), n)))

def redo_spec(+t: T.Node, +p: List<&2, T.Dir>, d: T.Dir, x: Nat) -> T.Step:
  redo_spec_at(S.node_at(p, t), t, p, d, x)

def quiet_of(m: Maybe<&2, T.Node>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{n}:
      S.quiet(n)
def quiet_at(p: List<&2, T.Dir>, t: T.Node) -> Bool:
  quiet_of(S.node_at(p, t))

def is_failed(st: T.Status) -> Bool:
  match st:
    case T.Running{}:
      False{}
    case T.Finished{}:
      False{}
    case T.Failed{}:
      True{}
    case T.Cancelled{}:
      False{}

def write_is(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a b:
    case None{} None{}:
      True{}
    case None{} Some{y}:
      False{}
    case Some{x} None{}:
      False{}
    case Some{x} Some{y}:
      Nat.is_eq(x, y)

def patch_is(a: List<&2, Maybe<&2, Nat>>, b: List<&2, Maybe<&2, Nat>>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, yt}:
      False{}
    case Con{x, xt} Nil{}:
      False{}
    case Con{x, xt} Con{y, yt}:
      Bool.and(write_is(x, y), patch_is(xt, yt))

def failed_with(m: Maybe<&2, T.Node>, q: List<&2, Maybe<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{n}:
      match n:
        case T.Leaf{+i}:
          Bool.and(is_failed(T.st_of(i)), patch_is(T.patch_of(i), q))
        case T.Split{+i, own, l, r}:
          Bool.and(Bool.and(is_failed(T.st_of(i)), patch_is(T.patch_of(i), q)), Bool.and(S.quiet(l), S.quiet(r)))

def is_waits(a: T.Action) -> Bool:
  match a:
    case T.ReadMessage{}:
      False{}
    case T.Integrate{}:
      False{}
    case T.WorkOwn{}:
      False{}
    case T.Waits{}:
      True{}

def idle(v: T.View) -> Bool:
  match v:
    case T.View{m, n, w}:
      Bool.and(Bool.not(m), Bool.and(Nat.is_eq(n, 0n), Bool.not(w)))

def w_bools.items(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      Wr.put_bool(x, w_bools.items(t, rest))

def w_bools(+xs: List<&2, Bool>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Bool, xs), w_bools.items(xs, rest))

def w_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def w_patch.items(xs: List<&2, Maybe<&2, Nat>>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      w_mnat(x, w_patch.items(t, rest))

def w_patch(+xs: List<&2, Maybe<&2, Nat>>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Maybe<&2, Nat>, xs), w_patch.items(xs, rest))

def dir_tag(d: T.Dir) -> Nat:
  match d:
    case T.GoL{}:
      0n
    case T.GoR{}:
      1n

def w_path.items(ps: List<&2, T.Dir>, rest: String) -> String:
  match ps:
    case Nil{}:
      rest
    case Con{p, t}:
      Wr.put_nat(dir_tag(p), w_path.items(t, rest))

def w_path(+ps: List<&2, T.Dir>, rest: String) -> String:
  Wr.put_nat(List.length(&2, T.Dir, ps), w_path.items(ps, rest))

def w_lim(l: T.Lim, rest: String) -> String:
  match l:
    case T.Unlimited{}:
      Wr.put_nat(0n, rest)
    case T.Value{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def status_tag(st: T.Status) -> Nat:
  match st:
    case T.Running{}:
      0n
    case T.Finished{}:
      1n
    case T.Failed{}:
      2n
    case T.Cancelled{}:
      3n

def w_info(i: T.Info, rest: String) -> String:
  match i:
    case T.Info{st, sc, lim, sp, dl, p}:
      Wr.put_nat(status_tag(st), w_bools(sc, w_lim(lim, Wr.put_nat(sp, w_lim(dl, w_patch(p, rest))))))

def w_node(t: T.Node, rest: String) -> String:
  match t:
    case T.Leaf{i}:
      Wr.put_nat(0n, w_info(i, rest))
    case T.Split{i, own, l, r}:
      Wr.put_nat(1n, w_info(i, w_bools(own, w_node(l, w_node(r, rest)))))

def w_bounds(b: T.Bounds, rest: String) -> String:
  match b:
    case T.Bounds{d, n, m}:
      Wr.put_nat(d, Wr.put_nat(n, Wr.put_nat(m, rest)))

def w_ev(e: T.Ev, rest: String) -> String:
  match e:
    case T.EvSplit{at, own, ls, rs, hold}:
      Wr.put_nat(0n, w_path(at, w_bools(own, w_bools(ls, w_bools(rs, Wr.put_nat(hold, rest))))))
    case T.EvSpend{at, n}:
      Wr.put_nat(1n, w_path(at, Wr.put_nat(n, rest)))
    case T.EvFinish{at, p}:
      Wr.put_nat(2n, w_path(at, w_patch(p, rest)))
    case T.EvFail{at, p}:
      Wr.put_nat(3n, w_path(at, w_patch(p, rest)))
    case T.EvCancel{at}:
      Wr.put_nat(4n, w_path(at, rest))
    case T.EvRedo{at, side, x}:
      Wr.put_nat(5n, w_path(at, Wr.put_nat(dir_tag(side), Wr.put_nat(x, rest))))
    case T.EvTick{now}:
      Wr.put_nat(6n, Wr.put_nat(now, rest))

def w_view(v: T.View, rest: String) -> String:
  match v:
    case T.View{m, n, w}:
      Wr.put_bool(m, Wr.put_nat(n, Wr.put_bool(w, rest)))

def w_help(h: C.Help, rest: String) -> String:
  match h:
    case C.Help{at, st, lim, sp, dl}:
      w_path(at, Wr.put_nat(status_tag(st), w_lim(lim, Wr.put_nat(sp, w_lim(dl, rest)))))

def w_helps.items(hs: List<&2, C.Help>, rest: String) -> String:
  match hs:
    case Nil{}:
      rest
    case Con{h, t}:
      w_help(h, w_helps.items(t, rest))

def w_helps(+hs: List<&2, C.Help>, rest: String) -> String:
  Wr.put_nat(List.length(&2, C.Help, hs), w_helps.items(hs, rest))

def w_crown(c: C.Crown, rest: String) -> String:
  match c:
    case C.Crown{t, hs}:
      w_node(t, w_helps(hs, rest))

def w_cev(e: C.CEv, rest: String) -> String:
  match e:
    case C.OnTree{x}:
      Wr.put_nat(0n, w_ev(x, rest))
    case C.EvHelp{at, n}:
      Wr.put_nat(1n, w_path(at, Wr.put_nat(n, rest)))
    case C.EvHelpSpend{k, n}:
      Wr.put_nat(2n, Wr.put_nat(k, Wr.put_nat(n, rest)))
    case C.EvHelpEnd{k, ok}:
      Wr.put_nat(3n, Wr.put_nat(k, Wr.put_bool(ok, rest)))

def w_req(q: FAt.Req, rest: String) -> String:
  match q:
    case FAt.QStep{b, c, e}:
      Wr.put_nat(0n, w_bounds(b, w_crown(c, w_cev(e, rest))))
    case FAt.QOverlay{cur, a, s}:
      Wr.put_nat(1n, w_patch(cur, w_patch(a, w_bools(s, rest))))
    case FAt.QNext{v}:
      Wr.put_nat(2n, w_view(v, rest))
    case FAt.QFree{c, p}:
      Wr.put_nat(3n, w_crown(c, w_path(p, rest)))

def refusal_tag(w: T.Refusal) -> Nat:
  match w:
    case T.NoNode{}:
      0n
    case T.NotRunning{}:
      1n
    case T.NotLeaf{}:
      2n
    case T.TooDeep{}:
      3n
    case T.TooMany{}:
      4n
    case T.BadScopes{}:
      5n
    case T.NoBudget{}:
      6n
    case T.Unsettled{}:
      7n
    case T.NotRedoable{}:
      8n

def action_tag(a: T.Action) -> Nat:
  match a:
    case T.ReadMessage{}:
      0n
    case T.Integrate{}:
      1n
    case T.WorkOwn{}:
      2n
    case T.Waits{}:
      3n

def w_cstep(s: C.CStep) -> String:
  match s:
    case C.CTook{c}:
      Wr.put_nat(0n, w_crown(c, ""))
    case C.CRefused{w}:
      Wr.put_nat(1n, Wr.put_nat(refusal_tag(w), ""))

def w_mlim(m: Maybe<&2, T.Lim>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{l}:
      Wr.put_nat(1n, w_lim(l, ""))

def w_reply(q: FAt.Req) -> String:
  match q:
    case FAt.QStep{b, c, e}:
      w_cstep(C.hstep(b, c, e))
    case FAt.QOverlay{cur, +a, +s}:
      w_patch(T.overlay(cur, a, s), w_bools(T.conflicts(a, s), ""))
    case FAt.QNext{v}:
      Wr.put_nat(action_tag(T.next(v)), "")
    case FAt.QFree{c, p}:
      w_mlim(C.cfree(c, p))

def fit_bools(+xs: List<&2, Bool>) -> Bool:
  LawsBase.wire_fits(List.length(&2, Bool, xs))

def fit_patch.items(xs: List<&2, Maybe<&2, Nat>>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, t}:
      Bool.and(LawsBase.wire_mfits(x), fit_patch.items(t))

def fit_patch(+xs: List<&2, Maybe<&2, Nat>>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Maybe<&2, Nat>, xs)), fit_patch.items(xs))

def fit_path(+ps: List<&2, T.Dir>) -> Bool:
  LawsBase.wire_fits(List.length(&2, T.Dir, ps))

def fit_lim(l: T.Lim) -> Bool:
  match l:
    case T.Unlimited{}:
      True{}
    case T.Value{n}:
      LawsBase.wire_fits(n)

def fit_info(i: T.Info) -> Bool:
  match i:
    case T.Info{st, +sc, lim, sp, dl, +p}:
      Bool.and(fit_bools(sc), Bool.and(fit_lim(lim), Bool.and(LawsBase.wire_fits(sp), Bool.and(fit_lim(dl), fit_patch(p)))))

def fit_node(t: T.Node) -> Bool:
  match t:
    case T.Leaf{i}:
      fit_info(i)
    case T.Split{i, +own, l, r}:
      Bool.and(fit_info(i), Bool.and(fit_bools(own), Bool.and(fit_node(l), fit_node(r))))

def fit_bounds(b: T.Bounds) -> Bool:
  match b:
    case T.Bounds{d, n, m}:
      Bool.and(LawsBase.wire_fits(d), Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(m)))

def fit_ev(e: T.Ev) -> Bool:
  match e:
    case T.EvSplit{+at, +own, +ls, +rs, hold}:
      Bool.and(fit_path(at), Bool.and(fit_bools(own), Bool.and(fit_bools(ls), Bool.and(fit_bools(rs), LawsBase.wire_fits(hold)))))
    case T.EvSpend{+at, n}:
      Bool.and(fit_path(at), LawsBase.wire_fits(n))
    case T.EvFinish{+at, +p}:
      Bool.and(fit_path(at), fit_patch(p))
    case T.EvFail{+at, +p}:
      Bool.and(fit_path(at), fit_patch(p))
    case T.EvCancel{+at}:
      fit_path(at)
    case T.EvRedo{+at, side, x}:
      Bool.and(fit_path(at), LawsBase.wire_fits(x))
    case T.EvTick{now}:
      LawsBase.wire_fits(now)

def fit_view(v: T.View) -> Bool:
  match v:
    case T.View{m, n, w}:
      LawsBase.wire_fits(n)

def fit_help(h: C.Help) -> Bool:
  match h:
    case C.Help{+at, st, lim, sp, dl}:
      Bool.and(fit_path(at), Bool.and(fit_lim(lim), Bool.and(LawsBase.wire_fits(sp), fit_lim(dl))))

def fit_helps.items(hs: List<&2, C.Help>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, t}:
      Bool.and(fit_help(h), fit_helps.items(t))

def fit_helps(+hs: List<&2, C.Help>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, C.Help, hs)), fit_helps.items(hs))

def fit_crown(c: C.Crown) -> Bool:
  match c:
    case C.Crown{t, +hs}:
      Bool.and(fit_node(t), fit_helps(hs))

def fit_cev(e: C.CEv) -> Bool:
  match e:
    case C.OnTree{x}:
      fit_ev(x)
    case C.EvHelp{+at, n}:
      Bool.and(fit_path(at), LawsBase.wire_fits(n))
    case C.EvHelpSpend{k, n}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(n))
    case C.EvHelpEnd{k, ok}:
      LawsBase.wire_fits(k)

def fit_req(q: FAt.Req) -> Bool:
  match q:
    case FAt.QStep{b, c, e}:
      Bool.and(fit_bounds(b), Bool.and(fit_crown(c), fit_cev(e)))
    case FAt.QOverlay{+cur, +a, +s}:
      Bool.and(fit_patch(cur), Bool.and(fit_patch(a), fit_bools(s)))
    case FAt.QNext{v}:
      fit_view(v)
    case FAt.QFree{c, +p}:
      Bool.and(fit_crown(c), fit_path(p))

law agent_tree_split_is_spec:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +own: List<&2, Bool>
  for +ls: List<&2, Bool>
  for +rs: List<&2, Bool>
  for +hold: Nat
  {T.step(b, t, T.EvSplit{p, own, ls, rs, hold}) == split_spec(b, t, p, own, ls, rs, hold) : T.Step}

law agent_tree_halves_fair:
  for +c: Nat
  {fair(c, T.half_hi(T.Value{c}), T.half_lo(T.Value{c})) == True{} : Bool}

law agent_tree_halves_unlimited:
  {Bool.and(is_unlimited(T.half_hi(T.Unlimited{})), is_unlimited(T.half_lo(T.Unlimited{}))) == True{} : Bool}

def kid_deadline(t: T.Node) -> Maybe<&2, T.Lim>:
  match t:
    case T.Leaf{i}:
      None{}
    case T.Split{i, own, l, r}:
      Some{T.deadline_of(T.info(l))}

law agent_tree_split_reads_bounds:
  for d: Nat
  for k: Nat
  for +m: Nat
  for +x: Nat
  {kid_deadline(landed(T.step(T.Bounds{1n+d, 3n+k, m}, T.init([True{}, True{}], T.Unlimited{}, T.Value{x}), T.EvSplit{[], [False{}, False{}], [True{}, False{}], [False{}, True{}], 0n}), T.init([True{}, True{}], T.Unlimited{}, T.Value{x}))) == Some{T.Value{Nat.sub(x, m)}} : Maybe<&2, T.Lim>}

def kid_deadlines(t: T.Node) -> List<&2, T.Lim>:
  match t:
    case T.Leaf{i}:
      []
    case T.Split{i, own, l, r}:
      [T.deadline_of(T.info(l)), T.deadline_of(T.info(r))]

law agent_tree_split_margin_both:
  for d: Nat
  for k: Nat
  for +m: Nat
  for +x: Nat
  {kid_deadlines(landed(T.step(T.Bounds{1n+d, 3n+k, m}, T.init([True{}, True{}], T.Unlimited{}, T.Value{x}), T.EvSplit{[], [False{}, False{}], [True{}, False{}], [False{}, True{}], 0n}), T.init([True{}, True{}], T.Unlimited{}, T.Value{x}))) == [T.Value{Nat.sub(x, m)}, T.Value{Nat.sub(x, m)}] : List<&2, T.Lim>}

law agent_tree_run_none:
  for +b: T.Bounds
  for +t: T.Node
  {T.run([], b, t) == t : T.Node}

law agent_tree_run_last:
  for evs: List<&2, T.Ev>
  for +e: T.Ev
  for +b: T.Bounds
  for +t: T.Node
  {T.run(List.append(&2, T.Ev, evs, [e]), b, t) == landed(T.step(b, T.run(evs, b, t), e), T.run(evs, b, t)) : T.Node}

def admitted(s: T.Step) -> Bool:
  match s:
    case T.Took{n}:
      True{}
    case T.Refused{why}:
      False{}

law agent_tree_init_admits:
  for +b: T.Bounds
  for s: List<&2, Bool>
  for +lim: T.Lim
  for dl: T.Lim
  for +a: Nat
  {admitted(T.step(b, T.init(s, lim, dl), T.EvSpend{[], a})) == S.has(a, lim) : Bool}

law agent_tree_init_deadline:
  for +b: T.Bounds
  for +s: List<&2, Bool>
  for +lim: T.Lim
  for +dl: T.Lim
  for +now: Nat
  {S.is_running(landed(T.step(b, T.init(s, lim, dl), T.EvTick{now}), T.init(s, lim, dl))) == Bool.not(S.up(dl, now)) : Bool}

law agent_tree_init_unspent:
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {S.spent_all(T.init(s, lim, dl)) == 0n : Nat}

law agent_tree_init_blank:
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  for +f: List<&2, Nat>
  {T.apply(f, T.result(T.init(s, lim, dl))) == f : List<&2, Nat>}

law agent_tree_tiles_root:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for +s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {S.tile(T.run(evs, b, T.init(s, lim, dl))) == S.counts(s) : List<&2, Nat>}

law agent_tree_apply_lands:
  for x: Nat
  for +y: Nat
  for z: Nat
  for +f: List<&2, Nat>
  for +p: List<&2, Maybe<&2, Nat>>
  {[T.apply(x <> f, Some{y} <> p), T.apply(z <> f, None{} <> p)] == [y <> T.apply(f, p), z <> T.apply(f, p)] : List<&2, List<&2, Nat>>}

law agent_tree_apply_ends:
  for +f: List<&2, Nat>
  {T.apply(f, []) == f : List<&2, Nat>}

law agent_tree_apply_past_end:
  for +p: List<&2, Maybe<&2, Nat>>
  {T.apply([], p) == [] : List<&2, Nat>}

law agent_tree_overlay_applies:
  for +f: List<&2, Nat>
  for c: List<&2, Maybe<&2, Nat>>
  for +a: List<&2, Maybe<&2, Nat>>
  for +s: List<&2, Bool>
  {T.apply(f, T.overlay(c, a, s)) == T.apply(T.apply(f, c), S.restrict(a, s)) : List<&2, Nat>}

law agent_tree_conflicts_cover:
  for +a: List<&2, Maybe<&2, Nat>>
  for +s: List<&2, Bool>
  {S.or_mask(S.writes(S.restrict(a, s)), T.conflicts(a, s)) == S.writes(a) : List<&2, Bool>}

law agent_tree_conflicts_outside:
  for +a: List<&2, Maybe<&2, Nat>>
  for +s: List<&2, Bool>
  {S.disjoint(T.conflicts(a, s), s) == True{} : Bool}

law agent_tree_arrival_commutes:
  for +f: List<&2, Nat>
  for +c: List<&2, Maybe<&2, Nat>>
  for +a: List<&2, Maybe<&2, Nat>>
  for +sa: List<&2, Bool>
  for +x: List<&2, Maybe<&2, Nat>>
  for +sb: List<&2, Bool>
  for e: {S.disjoint(sa, sb) == True{} : Bool}
  {T.apply(f, T.overlay(T.overlay(c, a, sa), x, sb)) == T.apply(f, T.overlay(T.overlay(c, x, sb), a, sa)) : List<&2, Nat>}

law agent_tree_parallel_is_sequential:
  for +t: T.Node
  for +f: List<&2, Nat>
  for e: {S.tidy(t) == True{} : Bool}
  {T.apply(f, T.result(t)) == S.apply_seq(S.patches(t), f) : List<&2, Nat>}

law agent_tree_result_integrates:
  for +i: T.Info
  for own: List<&2, Bool>
  for +l: T.Node
  for +r: T.Node
  for +f: List<&2, Nat>
  {T.apply(f, T.result(T.Split{i, own, l, r})) == T.apply(T.apply(T.apply(f, S.restrict(T.result(l), T.scope_of(T.info(l)))), S.restrict(T.result(r), T.scope_of(T.info(r)))), T.patch_of(i)) : List<&2, Nat>}

law agent_tree_result_leaf:
  for +i: T.Info
  for +f: List<&2, Nat>
  {T.apply(f, T.result(T.Leaf{i})) == T.apply(f, T.patch_of(i)) : List<&2, Nat>}

law agent_tree_finish_is_spec:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  {T.step(b, t, T.EvFinish{p, q}) == finish_spec(t, p, q) : T.Step}

law agent_tree_no_orphan:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {S.no_orphan(T.run(evs, b, T.init(s, lim, dl))) == True{} : Bool}

law agent_tree_done_settled:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {S.done_settled(T.run(evs, b, T.init(s, lim, dl))) == True{} : Bool}

law agent_tree_cancel_quiets:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  {quiet_at(p, landed(T.step(b, t, T.EvCancel{p}), t)) == True{} : Bool}

law agent_tree_cancel_frame:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  {S.put(p, landed(T.step(b, t, T.EvCancel{p}), t), n) == t : T.Node}

def cancel_status(st: T.Status) -> T.Status:
  match st:
    case T.Running{}:
      T.Cancelled{}
    case T.Finished{}:
      T.Finished{}
    case T.Failed{}:
      T.Failed{}
    case T.Cancelled{}:
      T.Cancelled{}

def status_of(mn: Maybe<&2, T.Node>) -> Maybe<&2, T.Status>:
  match mn:
    case None{}:
      None{}
    case Some{y}:
      Some{T.st_of(T.info(y))}

def status_below(mn: Maybe<&2, T.Node>, q: List<&2, T.Dir>) -> Maybe<&2, T.Status>:
  match mn:
    case None{}:
      None{}
    case Some{x}:
      status_of(S.node_at(q, x))

law agent_tree_cancel_marks:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +n: T.Node
  for +q: List<&2, T.Dir>
  for m: T.Node
  for +e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for f: {S.node_at(q, n) == Some{m} : Maybe<&2, T.Node>}
  {status_below(S.node_at(p, landed(T.step(b, t, T.EvCancel{p}), t)), q) == Some{cancel_status(T.st_of(T.info(m)))} : Maybe<&2, T.Status>}

def cancel_info_spec(i: T.Info) -> T.Info:
  match i:
    case T.Info{st, s, lim, sp, dl, q}:
      T.Info{cancel_status(st), s, lim, sp, dl, q}

def info_of(mn: Maybe<&2, T.Node>) -> Maybe<&2, T.Info>:
  match mn:
    case None{}:
      None{}
    case Some{y}:
      Some{T.info(y)}

def info_below(mn: Maybe<&2, T.Node>, q: List<&2, T.Dir>) -> Maybe<&2, T.Info>:
  match mn:
    case None{}:
      None{}
    case Some{x}:
      info_of(S.node_at(q, x))

law agent_tree_cancel_keeps:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +n: T.Node
  for +q: List<&2, T.Dir>
  for m: T.Node
  for +e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for f: {S.node_at(q, n) == Some{m} : Maybe<&2, T.Node>}
  {info_below(S.node_at(p, landed(T.step(b, t, T.EvCancel{p}), t)), q) == Some{cancel_info_spec(T.info(m))} : Maybe<&2, T.Info>}

def unstatus_info(i: T.Info) -> T.Info:
  match i:
    case T.Info{st, s, lim, sp, dl, q}:
      T.Info{T.Running{}, s, lim, sp, dl, q}

def unstatus(t: T.Node) -> T.Node:
  match t:
    case T.Leaf{i}:
      T.Leaf{unstatus_info(i)}
    case T.Split{i, own, l, r}:
      T.Split{unstatus_info(i), own, unstatus(l), unstatus(r)}

def unstatus_of(mn: Maybe<&2, T.Node>) -> Maybe<&2, T.Node>:
  match mn:
    case None{}:
      None{}
    case Some{x}:
      Some{unstatus(x)}

law agent_tree_cancel_shape:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +n: T.Node
  for +e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  {unstatus_of(S.node_at(p, landed(T.step(b, t, T.EvCancel{p}), t))) == Some{unstatus(n)} : Maybe<&2, T.Node>}

law agent_tree_cancel_needs_node:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for e: {S.node_at(p, t) == None{} : Maybe<&2, T.Node>}
  {T.step(b, t, T.EvCancel{p}) == T.Refused{T.NoNode{}} : T.Step}

law agent_tree_cancel_takes:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  {took(T.step(b, t, T.EvCancel{p})) == True{} : Bool}

law agent_tree_fail_needs_node:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for e: {S.node_at(p, t) == None{} : Maybe<&2, T.Node>}
  {T.step(b, t, T.EvFail{p, q}) == T.Refused{T.NoNode{}} : T.Step}

law agent_tree_fail_quiets:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for r: {S.is_running(n) == True{} : Bool}
  {failed_with(S.node_at(p, landed(T.step(b, t, T.EvFail{p, q}), t)), q) == True{} : Bool}

law agent_tree_fail_frame:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  {S.put(p, landed(T.step(b, t, T.EvFail{p, q}), t), n) == t : T.Node}

def patch_info(i: T.Info, q: List<&2, Maybe<&2, Nat>>) -> T.Info:
  match i:
    case T.Info{st, s, lim, sp, dl, p}:
      T.Info{st, s, lim, sp, dl, q}

def with_patch(n: T.Node, q: List<&2, Maybe<&2, Nat>>) -> T.Node:
  match n:
    case T.Leaf{i}:
      T.Leaf{patch_info(i, q)}
    case T.Split{i, own, l, r}:
      T.Split{patch_info(i, q), own, l, r}

law agent_tree_fail_shape:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for +n: T.Node
  for +e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for r: {S.is_running(n) == True{} : Bool}
  {unstatus_of(S.node_at(p, landed(T.step(b, t, T.EvFail{p, q}), t))) == Some{unstatus(with_patch(n, q))} : Maybe<&2, T.Node>}

law agent_tree_fail_marks:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for +n: T.Node
  for +d: T.Dir
  for +rest: List<&2, T.Dir>
  for m: T.Node
  for +e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for r: {S.is_running(n) == True{} : Bool}
  for f: {S.node_at(Con{d, rest}, n) == Some{m} : Maybe<&2, T.Node>}
  {status_below(S.node_at(p, landed(T.step(b, t, T.EvFail{p, q}), t)), Con{d, rest}) == Some{cancel_status(T.st_of(T.info(m)))} : Maybe<&2, T.Status>}

law agent_tree_fail_needs_running:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for r: {S.is_running(n) == False{} : Bool}
  {T.step(b, t, T.EvFail{p, q}) == T.Refused{T.NotRunning{}} : T.Step}

law agent_tree_spend_is_spec:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +a: Nat
  {T.step(b, t, T.EvSpend{p, a}) == spend_spec(t, p, a) : T.Step}

law agent_tree_info_reads:
  for +i: T.Info
  for own: List<&2, Bool>
  for l: T.Node
  for r: T.Node
  {[fields(T.info(T.Leaf{i})), fields(T.info(T.Split{i, own, l, r}))] == [i, i] : List<&2, T.Info>}

law agent_tree_spend_binds:
  for +b: T.Bounds
  for +s: List<&2, Bool>
  for +a: Nat
  for +c: Nat
  for +k: Nat
  for +dl: T.Lim
  {[T.step(b, T.init(s, T.Value{Nat.add(a, Nat.add(c, k))}, dl), T.EvSpend{[], a}), T.step(b, T.Leaf{T.Info{T.Running{}, s, T.Value{Nat.add(a, Nat.add(c, k))}, a, dl, []}}, T.EvSpend{[], c}), T.step(b, T.Leaf{T.Info{T.Running{}, s, T.Value{Nat.add(a, Nat.add(c, k))}, Nat.add(a, c), dl, []}}, T.EvSpend{[], 1n+k})] == [T.Took{T.Leaf{T.Info{T.Running{}, s, T.Value{Nat.add(a, Nat.add(c, k))}, a, dl, []}}}, T.Took{T.Leaf{T.Info{T.Running{}, s, T.Value{Nat.add(a, Nat.add(c, k))}, Nat.add(a, c), dl, []}}}, T.Refused{T.NoBudget{}}] : List<&2, T.Step>}

law agent_tree_budget_holds:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for +lim: T.Lim
  for dl: T.Lim
  {S.has(S.spent_all(T.run(evs, b, T.init(s, lim, dl))), lim) == True{} : Bool}

law agent_tree_deadlines_down:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {S.deadlines_down(T.run(evs, b, T.init(s, lim, dl))) == True{} : Bool}

law agent_tree_tick_none_late:
  for +b: T.Bounds
  for +t: T.Node
  for +now: Nat
  {S.none_late(landed(T.step(b, t, T.EvTick{now}), t), now) == True{} : Bool}

law agent_tree_tick_keeps_on_time:
  for +b: T.Bounds
  for +t: T.Node
  for +now: Nat
  for e: {S.none_late(t, now) == True{} : Bool}
  {T.step(b, t, T.EvTick{now}) == T.Took{t} : T.Step}

def late(+n: T.Node, +now: Nat) -> Bool:
  Bool.and(S.is_running(n), S.up(T.deadline_of(T.info(n)), now))

def on_time_path(p: List<&2, T.Dir>, +t: T.Node, +now: Nat) -> Bool:
  match p:
    case Nil{}:
      Bool.not(late(t, now))
    case Con{d, rest}:
      match d:
        case T.GoL{}:
          match t:
            case T.Leaf{+i}:
              Bool.not(late(T.Leaf{i}, now))
            case T.Split{+i, +own, +l, +r}:
              Bool.and(Bool.not(late(T.Split{i, own, l, r}, now)), on_time_path(rest, l, now))
        case T.GoR{}:
          match t:
            case T.Leaf{+i}:
              Bool.not(late(T.Leaf{i}, now))
            case T.Split{+i, +own, +l, +r}:
              Bool.and(Bool.not(late(T.Split{i, own, l, r}, now)), on_time_path(rest, r, now))

def runs_at(m: Maybe<&2, T.Node>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{n}:
      S.is_running(n)

law agent_tree_tick_cancels_only_late:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +now: Nat
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for r: {S.is_running(n) == True{} : Bool}
  for o: {on_time_path(p, t, now) == True{} : Bool}
  {runs_at(S.node_at(p, landed(T.step(b, t, T.EvTick{now}), t))) == True{} : Bool}

law agent_tree_tick_cancels_late_below:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +now: Nat
  for +n: T.Node
  for e: {S.node_at(p, t) == Some{n} : Maybe<&2, T.Node>}
  for o: {on_time_path(p, t, now) == False{} : Bool}
  {runs_at(S.node_at(p, landed(T.step(b, t, T.EvTick{now}), t))) == False{} : Bool}

law agent_tree_tick_shape:
  for +b: T.Bounds
  for +t: T.Node
  for +now: Nat
  {unstatus(landed(T.step(b, t, T.EvTick{now}), t)) == unstatus(t) : T.Node}

def tick_move(old: T.Status, x: T.Status) -> Bool:
  match old:
    case T.Running{}:
      match x:
        case T.Running{}:
          True{}
        case T.Finished{}:
          False{}
        case T.Failed{}:
          False{}
        case T.Cancelled{}:
          True{}
    case T.Finished{}:
      match x:
        case T.Running{}:
          False{}
        case T.Finished{}:
          True{}
        case T.Failed{}:
          False{}
        case T.Cancelled{}:
          False{}
    case T.Failed{}:
      match x:
        case T.Running{}:
          False{}
        case T.Finished{}:
          False{}
        case T.Failed{}:
          True{}
        case T.Cancelled{}:
          False{}
    case T.Cancelled{}:
      match x:
        case T.Running{}:
          False{}
        case T.Finished{}:
          False{}
        case T.Failed{}:
          False{}
        case T.Cancelled{}:
          True{}

def tick_moves(new: Maybe<&2, T.Status>, old: T.Status) -> Bool:
  match new:
    case None{}:
      False{}
    case Some{x}:
      tick_move(old, x)

law agent_tree_tick_marks:
  for +b: T.Bounds
  for +t: T.Node
  for +now: Nat
  for +q: List<&2, T.Dir>
  for +m: T.Node
  for e: {S.node_at(q, t) == Some{m} : Maybe<&2, T.Node>}
  {tick_moves(status_of(S.node_at(q, landed(T.step(b, t, T.EvTick{now}), t))), T.st_of(T.info(m))) == True{} : Bool}

law agent_tree_depth_bound:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {Nat.is_le(S.depth(T.run(evs, b, T.init(s, lim, dl))), T.bound_depth(b)) == True{} : Bool}

law agent_tree_nodes_bound:
  for evs: List<&2, T.Ev>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  for e: {Nat.is_le(1n, T.bound_nodes(b)) == True{} : Bool}
  {Nat.is_le(S.nodes(T.run(evs, b, T.init(s, lim, dl))), T.bound_nodes(b)) == True{} : Bool}

law agent_tree_depth_configured:
  for evs: List<&2, T.Ev>
  for +d: Nat
  for n: Nat
  for m: Nat
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {Nat.is_le(S.depth(T.run(evs, T.Bounds{d, n, m}, T.init(s, lim, dl))), d) == True{} : Bool}

law agent_tree_nodes_configured:
  for evs: List<&2, T.Ev>
  for d: Nat
  for +n: Nat
  for m: Nat
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {Nat.is_le(S.nodes(T.run(evs, T.Bounds{d, 1n+n, m}, T.init(s, lim, dl))), 1n+n) == True{} : Bool}

law agent_tree_depth_reads_config:
  for +d: Nat
  for n: Nat
  for m: Nat
  {T.bound_depth(T.Bounds{d, n, m}) == d : Nat}

law agent_tree_nodes_reads_config:
  for d: Nat
  for +n: Nat
  for m: Nat
  {T.bound_nodes(T.Bounds{d, n, m}) == n : Nat}

law agent_tree_margin_reads_config:
  for d: Nat
  for n: Nat
  for +m: Nat
  {T.bound_margin(T.Bounds{d, n, m}) == m : Nat}

law agent_tree_next_waits_iff_idle:
  for +v: T.View
  {is_waits(T.next(v)) == idle(v) : Bool}

law agent_tree_next_message_first:
  for n: Nat
  for w: Bool
  {T.next(T.View{True{}, n, w}) == T.ReadMessage{} : T.Action}

law agent_tree_next_integrates_first:
  for n: Nat
  for w: Bool
  {T.next(T.View{False{}, 1n+n, w}) == T.Integrate{} : T.Action}

law agent_tree_next_works_own:
  {T.next(T.View{False{}, 0n, True{}}) == T.WorkOwn{} : T.Action}

law agent_tree_redo_is_spec:
  for +b: T.Bounds
  for +t: T.Node
  for +p: List<&2, T.Dir>
  for +d: T.Dir
  for +x: Nat
  {T.step(b, t, T.EvRedo{p, d, x}) == redo_spec(t, p, d, x) : T.Step}

law agent_tree_entry_answers:
  for +q: FAt.Req
  for fit: {fit_req(q) == True{} : Bool}
  {FAt.ffi(w_req(q, "")) == w_reply(q) : String}

law agent_tree_entry_reads:
  for +q: FAt.Req
  for +rest: String
  for fit: {fit_req(q) == True{} : Bool}
  {FAt.get_req(w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FAt.Req>}

law agent_tree_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FAt.ffi(s)) == False{} : Bool}
  exs q: FAt.Req
  {s == w_req(q, "") : String} & {fit_req(q) == True{} : Bool}

law agent_tree_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FAt.ffi(s)) == True{} : Bool}
  {FAt.ffi(s) == Wr.err("agent_tree: malformed request") : String}

law agent_tree_entry_example:
  {[FAt.ffi("0,3,7,0,0,0,2,TT1,10,0,0,0,0,0,0,0,2,FF2,TF2,FT0,"), FAt.ffi("0,3,2,0,0,0,2,TT1,10,0,0,0,0,0,0,0,2,FF2,TF2,FT0,"), FAt.ffi("0,3,7,0,0,0,2,TT1,10,0,0,0,0,1,0,4,"), FAt.ffi("0,3,7,0,0,0,2,TT1,10,0,0,0,1,0,0,1,4,0,0,2,0,3,"), FAt.ffi("1,2,1,5,0,2,0,1,7,2,TF"), FAt.ffi("2,F2,T"), FAt.ffi("3,0,0,2,TT1,10,3,0,0,0,0,"), FAt.ffi("3,0,0,2,TT1,10,3,0,0,0,1,0,"), FAt.ffi("4,"), FAt.ffi("1,2,1,5,0,2,0,1,7,3,TF"), FAt.ffi("2,F2,TX")] == ["0,1,0,2,TT1,10,0,0,0,2,FF0,0,2,TF1,5,0,0,0,0,0,2,FT1,5,0,0,0,0,", "1,4,", "0,0,0,2,TT1,10,0,0,0,1,0,0,1,4,0,0,", "0,0,0,2,TT1,10,0,0,0,1,0,0,1,4,3,0,", "2,1,5,0,2,FT", "1,", "1,1,7,", "0,", Wr.err("agent_tree: malformed request"), Wr.err("agent_tree: malformed request"), Wr.err("agent_tree: malformed request")] : List<&2, String>}
