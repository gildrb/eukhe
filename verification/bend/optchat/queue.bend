import Base
import ./bits.bend as OBits
import ./node.bend as ONode
import ./info.bend as OInfo
import ./state.bend as OState

def cand.emit(stop: Bool, built: Bool, free: Bool, +h: ONode.Node, rec: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match stop built free:
    case True{} _ _:
      Nil{}
    case False{} True{} _:
      rec
    case False{} False{} True{}:
      h <> rec
    case False{} False{} False{}:
      rec

def cand.view(v: List<&2, ONode.Node>, +info: OInfo.Info, +busy: List<&2, ONode.Node>, +jobs: Nat, +unb: Nat, room: Nat) -> List<&2, ONode.Node>:
  match v room:
    case Nil{} _:
      Nil{}
    case h <> rest 0n:
      Nil{}
    case +h <> rest 1n+r:
      +built = OInfo.Info.built(info, h)
      +free = Bool.not(ONode.Nodes.has(busy, h))
      cand.emit(Nat.is_ge(unb, jobs), built, free, h, cand.view(rest, info, busy, jobs, Nat.add(unb, OBits.bit(Bool.not(built), 0n)), Nat.sub(1n+r, OBits.bit(Bool.and(Bool.not(built), free), 0n))))

def cand.ready(rs: List<&2, ONode.Node>, +busy: List<&2, ONode.Node>, room: Nat) -> List<&2, ONode.Node>:
  match rs room:
    case Nil{} _:
      Nil{}
    case h <> rest 0n:
      Nil{}
    case +h <> rest 1n+r:
      +free = Bool.not(ONode.Nodes.has(busy, h))
      ONode.Nodes.keep(free, h, cand.ready(rest, busy, Nat.sub(1n+r, OBits.bit(free, 0n))))

def cands.with(+s: OState.St, +room: Nat, c0: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  +c = c0
  List.append(&2, ONode.Node, c, cand.ready(OState.St.ready(s), OState.St.busy(s), Nat.sub(room, List.length(&2, ONode.Node, c))))

def cands(+cfg: OState.Cfg, +s: OState.St) -> List<&2, ONode.Node>:
  +room = Nat.sub(OState.Cfg.jobs(cfg), List.length(&2, ONode.Node, OState.St.busy(s)))
  cands.with(s, room, cand.view(OState.St.view(s), OState.St.info(s), OState.St.busy(s), OState.Cfg.jobs(cfg), 0n, room))

def cands.need(+cfg: OState.Cfg, +s: OState.St) -> List<&2, ONode.Node>:
  cand.view(OState.St.view(s), OState.St.info(s), OState.St.busy(s), OState.Cfg.jobs(cfg), 0n, Nat.sub(OState.Cfg.jobs(cfg), List.length(&2, ONode.Node, OState.St.busy(s))))

def lines.keep(go: Bool, +h: ONode.Node, rec: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match go:
    case False{}:
      Nil{}
    case True{}:
      h <> rec

def lines.before(+due: Nat, v: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match v:
    case Nil{}:
      Nil{}
    case +h <> rest:
      lines.keep(Nat.is_lt(ONode.Node.start(h), due), h, lines.before(due, rest))

def nodes.before(+due: Nat, ns: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match ns:
    case Nil{}:
      Nil{}
    case +h <> rest:
      ONode.Nodes.keep(Nat.is_lt(ONode.Node.start(h), due), h, nodes.before(due, rest))

def St.due(+due: Nat, s: OState.St) -> OState.St:
  match s:
    case OState.St{t, info, view, shrink, cview, ready, busy}:
      OState.St{t, info, lines.before(due, view), shrink, cview, nodes.before(due, ready), busy}

def cands.due(+cfg: OState.Cfg, +s: OState.St, +due: Nat) -> List<&2, ONode.Node>:
  cands(cfg, St.due(due, s))

def cands.need.due(+cfg: OState.Cfg, +s: OState.St, +due: Nat) -> List<&2, ONode.Node>:
  cands.need(cfg, St.due(due, s))

def busy.need(+info: OInfo.Info, +v: List<&2, ONode.Node>, bs: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> rest:
      ONode.Nodes.keep(Bool.and(ONode.Nodes.has(v, b), Bool.not(OInfo.Info.built(info, b))), b, busy.need(info, v, rest))

def St.wait(s: OState.St) -> OState.St:
  match s:
    case OState.St{t, +info, +view, shrink, cview, ready, busy}:
      OState.St{t, info, view, shrink, cview, ready, busy.need(info, view, busy)}

def busy.held(+info: OInfo.Info, +v: List<&2, ONode.Node>, bs: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> rest:
      ONode.Nodes.keep(Bool.not(Bool.and(ONode.Nodes.has(v, b), Bool.not(OInfo.Info.built(info, b)))), b, busy.held(info, v, rest))

def St.held(s: OState.St) -> List<&2, ONode.Node>:
  match s:
    case OState.St{t, +info, +view, shrink, cview, ready, busy}:
      busy.held(info, view, busy)
