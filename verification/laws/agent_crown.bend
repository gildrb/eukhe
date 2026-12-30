import Base
import ../bend/agent_tree.bend as T
import ../bend/agent_crown.bend as A
import ../spec/agents/agent_tree.bend as S
import ../spec/agents/agent_crown.bend as CS
import ./agent_tree.bend as AgentTree

def cdecided(m: Maybe<&2, T.Refusal>, c: A.Crown) -> A.CStep:
  match m:
    case None{}:
      A.CTook{c}
    case Some{why}:
      A.CRefused{why}

def clanded(s: A.CStep, c: A.Crown) -> A.Crown:
  match s:
    case A.CTook{n}:
      n
    case A.CRefused{why}:
      c

def ctook(s: A.CStep) -> Bool:
  match s:
    case A.CTook{n}:
      True{}
    case A.CRefused{why}:
      False{}

def took(s: T.Step) -> Bool:
  match s:
    case T.Took{n}:
      True{}
    case T.Refused{why}:
      False{}

def lifted(s: T.Step) -> A.CStep:
  match s:
    case T.Took{n}:
      A.CTook{A.Crown{n, []}}
    case T.Refused{why}:
      A.CRefused{why}

def tick_up(dl: T.Lim, e: T.Ev) -> Bool:
  match e:
    case T.EvSplit{at, own, ls, rs, hold}:
      False{}
    case T.EvSpend{at, n}:
      False{}
    case T.EvFinish{at, q}:
      False{}
    case T.EvFail{at, q}:
      False{}
    case T.EvCancel{at}:
      False{}
    case T.EvRedo{at, side, extra}:
      False{}
    case T.EvTick{now}:
      S.up(dl, now)

def stopped(stop: Bool, st: T.Status) -> T.Status:
  match stop:
    case True{}:
      T.Cancelled{}
    case False{}:
      st

def swept(+t: T.Node, +e: T.Ev, hs: List<&2, A.Help>) -> List<&2, A.Help>:
  match hs:
    case Nil{}:
      []
    case Con{h, rest}:
      match h:
        case A.Help{+p, +st, lim, sp, +dl}:
          A.Help{p, stopped(Bool.and(T.running(st), Bool.or(Bool.not(CS.runs_at(S.node_at(p, t))), tick_up(dl, e))), st), lim, sp, dl} <> swept(t, e, rest)

def tree_spec_of(s: T.Step, +hs: List<&2, A.Help>, +e: T.Ev) -> A.CStep:
  match s:
    case T.Took{x}:
      +t2 = CS.unview_of(x, hs)
      A.CTook{A.Crown{t2, swept(t2, e, hs)}}
    case T.Refused{why}:
      A.CRefused{why}

def tree_spec(+b: T.Bounds, +c: A.Crown, +e: T.Ev) -> A.CStep:
  tree_spec_of(T.step(CS.bounds(b, c), CS.view(c), e), CS.helps_of(c), e)

def granted(room: T.Lim, a: Nat) -> T.Lim:
  match room:
    case T.Unlimited{}:
      T.Unlimited{}
    case T.Value{m}:
      T.Value{a}

def help_spec_at(m: Maybe<&2, T.Node>, +b: T.Bounds, +t: T.Node, +hs: List<&2, A.Help>, +p: List<&2, T.Dir>, +a: Nat) -> A.CStep:
  match m:
    case None{}:
      A.CRefused{T.NoNode{}}
    case Some{+n}:
      cdecided(AgentTree.first_failed([AgentTree.Check{S.is_running(n), T.NotRunning{}}, AgentTree.Check{Nat.is_le(Nat.add(Nat.add(S.nodes(t), CS.count(hs)), 1n), T.bound_nodes(b)), T.TooMany{}}, AgentTree.Check{S.has(a, S.room(n)), T.NoBudget{}}]), A.Crown{t, List.append(&2, A.Help, hs, [A.Help{p, T.Running{}, granted(S.room(n), a), 0n, S.minus(T.deadline_of(T.info(n)), T.bound_margin(b))}])})

def help_spec(+b: T.Bounds, c: A.Crown, +p: List<&2, T.Dir>, +a: Nat) -> A.CStep:
  match c:
    case A.Crown{+t, +hs}:
      help_spec_at(S.node_at(p, CS.view_of(t, hs)), b, t, hs, p, a)

def spend_spec_at(m: Maybe<&2, A.Help>, +t: T.Node, +hs: List<&2, A.Help>, +k: Nat, +a: Nat) -> A.CStep:
  match m:
    case None{}:
      A.CRefused{T.NoNode{}}
    case Some{h}:
      match h:
        case A.Help{p, +st, +lim, +sp, dl}:
          cdecided(AgentTree.first_failed([AgentTree.Check{T.running(st), T.NotRunning{}}, AgentTree.Check{S.has(a, S.minus(lim, sp)), T.NoBudget{}}]), A.Crown{t, CS.set(hs, k, A.Help{p, st, lim, Nat.add(sp, a), dl})})

def help_spend_spec(c: A.Crown, +k: Nat, +a: Nat) -> A.CStep:
  match c:
    case A.Crown{+t, +hs}:
      spend_spec_at(CS.nth(hs, k), t, hs, k, a)

def settled(ok: Bool) -> T.Status:
  match ok:
    case True{}:
      T.Finished{}
    case False{}:
      T.Failed{}

def end_spec_at(m: Maybe<&2, A.Help>, +t: T.Node, +hs: List<&2, A.Help>, +k: Nat, ok: Bool) -> A.CStep:
  match m:
    case None{}:
      A.CRefused{T.NoNode{}}
    case Some{h}:
      match h:
        case A.Help{p, st, lim, sp, dl}:
          cdecided(AgentTree.first_failed([AgentTree.Check{T.running(st), T.NotRunning{}}]), A.Crown{t, CS.set(hs, k, A.Help{p, settled(ok), lim, sp, dl})})

def help_end_spec(c: A.Crown, +k: Nat, ok: Bool) -> A.CStep:
  match c:
    case A.Crown{+t, +hs}:
      end_spec_at(CS.nth(hs, k), t, hs, k, ok)

def help_quiet_at(+p: List<&2, T.Dir>, s: A.CStep) -> Bool:
  match s:
    case A.CTook{c}:
      CS.none_run_at(p, CS.helps_of(c))
    case A.CRefused{why}:
      True{}

law crown_help_is_spec:
  for +b: T.Bounds
  for +c: A.Crown
  for +p: List<&2, T.Dir>
  for +a: Nat
  {A.hstep(b, c, A.EvHelp{p, a}) == help_spec(b, c, p, a) : A.CStep}

law crown_help_spend_is_spec:
  for +b: T.Bounds
  for +c: A.Crown
  for +k: Nat
  for +a: Nat
  {A.hstep(b, c, A.EvHelpSpend{k, a}) == help_spend_spec(c, k, a) : A.CStep}

law crown_help_end_is_spec:
  for +b: T.Bounds
  for +c: A.Crown
  for +k: Nat
  for ok: Bool
  {A.hstep(b, c, A.EvHelpEnd{k, ok}) == help_end_spec(c, k, ok) : A.CStep}

law crown_tree_is_spec:
  for +b: T.Bounds
  for +c: A.Crown
  for +e: T.Ev
  {A.hstep(b, c, A.OnTree{e}) == tree_spec(b, c, e) : A.CStep}

law crown_tree_alone:
  for +b: T.Bounds
  for +t: T.Node
  for +e: T.Ev
  {A.hstep(b, A.Crown{t, []}, A.OnTree{e}) == lifted(T.step(b, t, e)) : A.CStep}

law crown_init_steps_as_tree:
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  for +e: T.Ev
  {A.hstep(b, A.cinit(s, lim, dl), A.OnTree{e}) == lifted(T.step(b, T.init(s, lim, dl), e)) : A.CStep}

law crown_init_root:
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {A.cinit(s, lim, dl) == A.Crown{T.Leaf{T.Info{T.Running{}, s, lim, 0n, dl, []}}, []} : A.Crown}

law crown_help_overlay_nothing:
  for +h: A.Help
  for +cur: List<&2, Maybe<&2, Nat>>
  for +a: List<&2, Maybe<&2, Nat>>
  {T.overlay(cur, a, A.hscope(h)) == cur : List<&2, Maybe<&2, Nat>>} & {T.conflicts(a, A.hscope(h)) == S.writes(a) : List<&2, Bool>}

def room_at(m: Maybe<&2, T.Node>) -> Maybe<&2, T.Lim>:
  match m:
    case None{}:
      None{}
    case Some{n}:
      Some{S.room(n)}

law crown_free_is_spec:
  for +c: A.Crown
  for +p: List<&2, T.Dir>
  {A.cfree(c, p) == room_at(S.node_at(p, CS.view(c))) : Maybe<&2, T.Lim>}

law crown_never_blocks:
  for +b: T.Bounds
  for +c: A.Crown
  for +p: List<&2, T.Dir>
  for +q: List<&2, Maybe<&2, Nat>>
  {ctook(A.hstep(b, c, A.OnTree{T.EvFinish{p, q}})) == took(T.step(CS.bounds(b, c), CS.view(c), T.EvFinish{p, q})) : Bool} & {help_quiet_at(p, A.hstep(b, c, A.OnTree{T.EvFinish{p, q}})) == True{} : Bool}

law crown_run_none:
  for +b: T.Bounds
  for +c: A.Crown
  {A.crun([], b, c) == c : A.Crown}

law crown_run_last:
  for evs: List<&2, A.CEv>
  for +e: A.CEv
  for +b: T.Bounds
  for +c: A.Crown
  {A.crun(List.append(&2, A.CEv, evs, [e]), b, c) == clanded(A.hstep(b, A.crun(evs, b, c), e), A.crun(evs, b, c)) : A.Crown}

law crown_no_orphan:
  for evs: List<&2, A.CEv>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  {CS.helps_placed(A.crun(evs, b, A.cinit(s, lim, dl))) == True{} : Bool}

law crown_budget_holds:
  for evs: List<&2, A.CEv>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for +m: Nat
  for dl: T.Lim
  {Nat.is_le(CS.crown_spent(A.crun(evs, b, A.cinit(s, T.Value{m}, dl))), m) == True{} : Bool}

law crown_nodes_bound:
  for evs: List<&2, A.CEv>
  for +b: T.Bounds
  for s: List<&2, Bool>
  for lim: T.Lim
  for dl: T.Lim
  for e: {Nat.is_le(1n, T.bound_nodes(b)) == True{} : Bool}
  {Nat.is_le(CS.crown_nodes(A.crun(evs, b, A.cinit(s, lim, dl))), T.bound_nodes(b)) == True{} : Bool}
