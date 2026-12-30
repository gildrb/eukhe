import Base
import ./node.bend as ONode
import ./info.bend as OInfo
import ./fit.bend as OFit
import ./state.bend as OState
import ./step.bend as OStep

type Built is Data:
  Built{n: ONode.Node, size: Nat}

def info.of(bs: List<&2, Built>, info: OInfo.Info) -> OInfo.Info:
  match bs:
    case Nil{}:
      info
    case Built{n, z} <> rest:
      info.of(rest, OInfo.Info.set(info, n, z))

def ready.of(bs: List<&2, Built>, +info: OInfo.Info, rs: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match bs:
    case Nil{}:
      rs
    case Built{n, z} <> rest:
      ready.of(rest, info, OStep.ready.note(info, n, rs))

def open.at(+cfg: OState.Cfg, +t: List<&2, Bool>, +info: OInfo.Info, +view: List<&2, ONode.Node>, shrink: Bool, ready: List<&2, ONode.Node>) -> OState.St:
  OState.St{t, info, view, shrink, OFit.fit.view(OFit.Last{}, t, OState.Cfg.cfloor(cfg), OState.Cfg.ph(cfg), info, view), ready, Nil{}}

def open.batch(r: List<&2, ONode.Node> & List<&2, ONode.Node>, +cfg: OState.Cfg, +t: List<&2, Bool>, +info: OInfo.Info, ready: List<&2, ONode.Node>) -> OState.St & Maybe<&2, List<&2, ONode.Node>>:
  (merged, view0) = r
  +view = view0
  (open.at(cfg, t, info, view, OFit.over(OState.Cfg.ph(cfg), info, view, OState.Cfg.floor(cfg)), ready), Some{merged})

def open.go(missed: Bool, +cfg: OState.Cfg, +t: List<&2, Bool>, +info: OInfo.Info, +view: List<&2, ONode.Node>, shrink: Bool, ready: List<&2, ONode.Node>) -> OState.St & Maybe<&2, List<&2, ONode.Node>>:
  match missed:
    case False{}:
      (open.at(cfg, t, info, view, shrink, ready), None{})
    case True{}:
      open.batch(OFit.fit(OFit.Last{}, t, OState.Cfg.floor(cfg), OState.Cfg.ph(cfg), info, view), cfg, t, info, ready)

def open(+cfg: OState.Cfg, +t: List<&2, Bool>, +bs: List<&2, Built>, +view: List<&2, ONode.Node>, shrink: Bool, missed: Bool) -> OState.St & Maybe<&2, List<&2, ONode.Node>>:
  +info = info.of(bs, OInfo.Info.empty())
  open.go(missed, cfg, t, info, view, shrink, ready.of(bs, info, Nil{}))
