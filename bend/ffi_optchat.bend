import Base
import ./wire.bend as W
import ./optchat/bits.bend as OBits
import ./optchat/node.bend as ONode
import ./optchat/state.bend as OState
import ./optchat/step.bend as OStep
import ./optchat/queue.bend as OQueue
import ./optchat/ctx.bend as OCtx
import ./optchat/open.bend as OOpen

type Q is Data:
  QMsg{}
  QBuilt{l: Nat, k: Nat, size: Nat}
  QStart{l: Nat, k: Nat}
  QFree{l: Nat, k: Nat}
  QWait{}
  QCands{due: Nat}
  QNeed{due: Nat}
  QCtx{l: Nat, k: Nat}
  QBusy{}

type Got is Data:
  Got{l: Nat, k: Nat, size: Nat}

type Line is Data:
  Line{l: Nat, k: Nat}

type Open is Data:
  Open{cfg: OState.Cfg, t: Nat, built: List<&2, Got>, view: List<&2, Line>, shrink: Bool, missed: Bool}

def node(l: Nat, k: Nat) -> ONode.Node:
  ONode.Node{l, OBits.Bits.of(k)}

def get_line.k(l: Nat, r: W.Dec<Nat>) -> W.Dec<Line>:
  match r:
    case W.Got{k, s}:
      W.Got{Line{l, k}, s}
    case W.Bad{}:
      W.Bad{}

def get_line.l(r: W.Dec<Nat>) -> W.Dec<Line>:
  match r:
    case W.Got{l, s}:
      get_line.k(l, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_line(s: String) -> W.Dec<Line>:
  get_line.l(W.get_nat(s))

def get_got.size(n: Line, r: W.Dec<Nat>) -> W.Dec<Got>:
  match n r:
    case Line{l, k} W.Got{z, s}:
      W.Got{Got{l, k, z}, s}
    case Line{l, k} W.Bad{}:
      W.Bad{}

def get_got.node(r: W.Dec<Line>) -> W.Dec<Got>:
  match r:
    case W.Got{n, s}:
      get_got.size(n, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_got(s: String) -> W.Dec<Got>:
  get_got.node(get_line(s))

def get_ev.built(r: W.Dec<Got>) -> W.Dec<Q>:
  match r:
    case W.Got{g, s}:
      match g:
        case Got{l, k, z}:
          W.Got{QBuilt{l, k, z}, s}
    case W.Bad{}:
      W.Bad{}

def get_ev.start(r: W.Dec<Line>) -> W.Dec<Q>:
  match r:
    case W.Got{n, s}:
      match n:
        case Line{l, k}:
          W.Got{QStart{l, k}, s}
    case W.Bad{}:
      W.Bad{}

def get_ev.free(r: W.Dec<Line>) -> W.Dec<Q>:
  match r:
    case W.Got{n, s}:
      match n:
        case Line{l, k}:
          W.Got{QFree{l, k}, s}
    case W.Bad{}:
      W.Bad{}

def get_ev.due.of(cands: Bool, d: Nat, s: String) -> W.Dec<Q>:
  match cands:
    case True{}:
      W.Got{QCands{d}, s}
    case False{}:
      W.Got{QNeed{d}, s}

def get_ev.due(cands: Bool, r: W.Dec<Nat>) -> W.Dec<Q>:
  match r:
    case W.Got{d, s}:
      get_ev.due.of(cands, d, s)
    case W.Bad{}:
      W.Bad{}

def get_ev.ctx(r: W.Dec<Line>) -> W.Dec<Q>:
  match r:
    case W.Got{n, s}:
      match n:
        case Line{l, k}:
          W.Got{QCtx{l, k}, s}
    case W.Bad{}:
      W.Bad{}

def get_ev.tag(n: Nat, s: String) -> W.Dec<Q>:
  match n:
    case 0n:
      W.Got{QMsg{}, s}
    case 1n:
      get_ev.built(get_got(s))
    case 2n:
      get_ev.start(get_line(s))
    case 3n:
      get_ev.free(get_line(s))
    case 4n:
      W.Got{QWait{}, s}
    case 5n:
      get_ev.due(True{}, W.get_nat(s))
    case 6n:
      get_ev.due(False{}, W.get_nat(s))
    case 7n:
      get_ev.ctx(get_line(s))
    case 8n:
      W.Got{QBusy{}, s}
    case 9n+p:
      W.Bad{}

def get_ev.go(r: W.Dec<Nat>) -> W.Dec<Q>:
  match r:
    case W.Got{n, s}:
      get_ev.tag(n, s)
    case W.Bad{}:
      W.Bad{}

def get_ev(s: String) -> W.Dec<Q>:
  get_ev.go(W.get_nat(s))

def get_open.missed(c: OState.Cfg, t: Nat, bs: List<&2, Got>, vs: List<&2, Line>, sh: Bool, r: W.Dec<Bool>) -> W.Dec<Open>:
  match r:
    case W.Got{m, s}:
      W.Got{Open{c, t, bs, vs, sh, m}, s}
    case W.Bad{}:
      W.Bad{}

def get_open.shrink(c: OState.Cfg, t: Nat, bs: List<&2, Got>, vs: List<&2, Line>, r: W.Dec<Bool>) -> W.Dec<Open>:
  match r:
    case W.Got{sh, s}:
      get_open.missed(c, t, bs, vs, sh, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_open.view(c: OState.Cfg, t: Nat, bs: List<&2, Got>, r: W.Dec<List<&2, Line>>) -> W.Dec<Open>:
  match r:
    case W.Got{vs, s}:
      get_open.shrink(c, t, bs, vs, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_open.built(c: OState.Cfg, t: Nat, r: W.Dec<List<&2, Got>>) -> W.Dec<Open>:
  match r:
    case W.Got{bs, s}:
      get_open.view(c, t, bs, W.get_list(~Line, ~get_line, s))
    case W.Bad{}:
      W.Bad{}

def get_open.t(c: OState.Cfg, r: W.Dec<Nat>) -> W.Dec<Open>:
  match r:
    case W.Got{t, s}:
      get_open.built(c, t, W.get_list(~Got, ~get_got, s))
    case W.Bad{}:
      W.Bad{}

def get_cfg.jobs(a: Nat, b: Nat, c: Nat, d: Nat, e: Nat, r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{f, s}:
      W.Got{OState.Cfg{a, b, c, d, e, f}, s}
    case W.Bad{}:
      W.Bad{}

def get_cfg.cfloor(a: Nat, b: Nat, c: Nat, d: Nat, r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{e, s}:
      get_cfg.jobs(a, b, c, d, e, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_cfg.cceil(a: Nat, b: Nat, c: Nat, r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{d, s}:
      get_cfg.cfloor(a, b, c, d, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_cfg.floor(a: Nat, b: Nat, r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{c, s}:
      get_cfg.cceil(a, b, c, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_cfg.ceil(a: Nat, r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{b, s}:
      get_cfg.floor(a, b, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_cfg.ph(r: W.Dec<Nat>) -> W.Dec<OState.Cfg>:
  match r:
    case W.Got{a, s}:
      get_cfg.ceil(a, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_cfg(s: String) -> W.Dec<OState.Cfg>:
  get_cfg.ph(W.get_nat(s))

def get_open.cfg(r: W.Dec<OState.Cfg>) -> W.Dec<Open>:
  match r:
    case W.Got{c, s}:
      get_open.t(c, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_open(s: String) -> W.Dec<Open>:
  get_open.cfg(get_cfg(s))

def put_node(n: ONode.Node, rest: String) -> String:
  match n:
    case ONode.Node{l, i}:
      W.put_nat(l, W.put_nat(OBits.Bits.val(i), rest))

def put_nodes(ns: List<&2, ONode.Node>, rest: String) -> String:
  W.put_list(~ONode.Node, ~put_node, ns, rest)

def put_batch(merged: List<&2, ONode.Node>, +s: OState.St) -> String:
  W.put_nat(1n, put_nodes(merged, put_nodes(OState.St.view(s), W.put_bool(OState.St.shrink(s), ""))))

def put_none() -> String:
  W.put_nat(0n, "")

type St is Data:
  Live{cfg: OState.Cfg, s: OState.St}
  Refused{}

def lines(vs: List<&2, Line>) -> List<&2, ONode.Node>:
  match vs:
    case Nil{}:
      Nil{}
    case Line{l, k} <> rest:
      node(l, k) <> lines(rest)

def gots(bs: List<&2, Got>) -> List<&2, OOpen.Built>:
  match bs:
    case Nil{}:
      Nil{}
    case Got{l, k, z} <> rest:
      OOpen.Built{node(l, k), z} <> gots(rest)

def open.answer(b: Maybe<&2, List<&2, ONode.Node>>, +s: OState.St) -> String:
  match b:
    case None{}:
      put_none()
    case Some{merged}:
      put_batch(merged, s)

def open.reply(+cfg: OState.Cfg, r: OState.St & Maybe<&2, List<&2, ONode.Node>>) -> St & String:
  (s0, b) = r
  +s = s0
  (Live{cfg, s}, open.answer(b, s))

def open.run(o: Open) -> St & String:
  match o:
    case Open{+cfg, t, bs, vs, sh, m}:
      open.reply(cfg, OOpen.open(cfg, OBits.Bits.of(t), gots(bs), lines(vs), sh, m))

def open.end(done: Bool, o: Open) -> St & String:
  match done:
    case True{}:
      open.run(o)
    case False{}:
      (Refused{}, W.err("optchat: malformed open"))

def open.go(d: W.Dec<Open>) -> St & String:
  match d:
    case W.Got{o, rest}:
      open.end(W.end(rest), o)
    case W.Bad{}:
      (Refused{}, W.err("optchat: malformed open"))

def open(input: String) -> St & String:
  open.go(get_open(input))

def fail() -> String:
  W.err("optchat: malformed event")

def msg.answer(grow: Bool, merged: List<&2, ONode.Node>, +s: OState.St) -> String:
  match grow:
    case False{}:
      put_none()
    case True{}:
      put_batch(merged, s)

def msg.reply(grow: Bool, r: OState.St & List<&2, ONode.Node>, +cfg: OState.Cfg) -> St & String:
  (s0, merged) = r
  +s = s0
  (Live{cfg, s}, msg.answer(grow, merged, s))

def msg.go(+grow: Bool, +cfg: OState.Cfg, +s: OState.St) -> St & String:
  msg.reply(grow, OStep.msg.go(grow, cfg, OBits.Bits.inc(OState.St.t(s)), OState.St.info(s), OStep.St.grown(s), List.append(&2, ONode.Node, OState.St.cview(s), [ONode.Node.leaf(OState.St.t(s))]), OState.St.ready(s), OState.St.busy(s)), cfg)

def done(+cfg: OState.Cfg, r: OState.St & List<&2, ONode.Node>) -> St & String:
  (s, b) = r
  (Live{cfg, s}, put_none())

def serve(+cfg: OState.Cfg, +s: OState.St, q: Q) -> St & String:
  match q:
    case QMsg{}:
      msg.go(OStep.St.batch(cfg, s), cfg, s)
    case QBuilt{l, k, z}:
      done(cfg, OStep.step(cfg, s, OState.Build{node(l, k), z}))
    case QStart{l, k}:
      done(cfg, OStep.step(cfg, s, OState.Start{node(l, k)}))
    case QFree{l, k}:
      done(cfg, OStep.step(cfg, s, OState.Free{node(l, k)}))
    case QWait{}:
      (Live{cfg, OQueue.St.wait(s)}, put_nodes(OQueue.St.held(s), ""))
    case QCands{d}:
      (Live{cfg, s}, put_nodes(OQueue.cands.due(cfg, s, d), ""))
    case QNeed{d}:
      (Live{cfg, s}, put_nodes(OQueue.cands.need.due(cfg, s, d), ""))
    case QCtx{l, k}:
      (Live{cfg, s}, put_nodes(OCtx.ctx(s, node(l, k)), ""))
    case QBusy{}:
      (Live{cfg, s}, W.put_nat(List.length(&2, ONode.Node, OState.St.busy(s)), ""))

def step.end(done: Bool, +cfg: OState.Cfg, +s: OState.St, q: Q) -> St & String:
  match done:
    case True{}:
      serve(cfg, s, q)
    case False{}:
      (Live{cfg, s}, fail())

def step.ev(+cfg: OState.Cfg, +s: OState.St, d: W.Dec<Q>) -> St & String:
  match d:
    case W.Got{q, rest}:
      step.end(W.end(rest), cfg, s, q)
    case W.Bad{}:
      (Live{cfg, s}, fail())

def step(st: St, input: String) -> St & String:
  match st:
    case Live{cfg, s}:
      step.ev(cfg, s, get_ev(input))
    case Refused{}:
      (Refused{}, W.err("optchat: the open was refused"))
