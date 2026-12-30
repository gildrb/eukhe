import Base
import ../../bend/optchat/bits.bend as OBits
import ../../bend/optchat/node.bend as ONode
import ../../bend/optchat/info.bend as OInfo
import ../../bend/optchat/fit.bend as OFit
import ../../bend/optchat/state.bend as OState
import ../../bend/optchat/step.bend as OStep
import ../../bend/optchat/queue.bend as OQueue
import ../../bend/optchat/ctx.bend as OCtx
import ../../spec/memory/optchat.bend as S

law optchat_cands_spec:
  for +cfg: OState.Cfg
  for +s: OState.St
  {OQueue.cands(cfg, s) == S.cands(cfg, s) : List<&2, ONode.Node>}

law optchat_need_spec:
  for +cfg: OState.Cfg
  for +s: OState.St
  {OQueue.cands.need(cfg, s) == S.need(cfg, s) : List<&2, ONode.Node>}

law optchat_ctx_exact:
  for +s: OState.St
  for +n: ONode.Node
  S.CtxOf(OState.St.info(s), S.ctx_bound(n), OCtx.ctx(s, n), OState.St.cview(s))

def oc_after(+cfg: OState.Cfg, +s: OState.St, e: OState.Ev) -> OState.St:
  Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, e))

def oc_merged(+cfg: OState.Cfg, +s: OState.St, e: OState.Ev) -> List<&2, ONode.Node>:
  Pair.snd(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, e))

law optchat_start_counts:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +n: ONode.Node
  for +m: ONode.Node
  {oc_after(cfg, s, OState.Start{n}) == S.with_busy(s, OState.St.busy(oc_after(cfg, s, OState.Start{n}))) : OState.St} & ({oc_merged(cfg, s, OState.Start{n}) == Nil{} : List<&2, ONode.Node>} & {S.count(OState.St.busy(oc_after(cfg, s, OState.Start{n})), m) == S.one_if(Bool.and(S.same(m, n), Bool.not(S.member(OState.St.busy(s), n))), S.count(OState.St.busy(s), m)) : Nat})

law optchat_free_counts:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +n: ONode.Node
  for +m: ONode.Node
  {oc_after(cfg, s, OState.Free{n}) == S.with_busy(s, OState.St.busy(oc_after(cfg, s, OState.Free{n}))) : OState.St} & ({oc_merged(cfg, s, OState.Free{n}) == Nil{} : List<&2, ONode.Node>} & {S.count(OState.St.busy(oc_after(cfg, s, OState.Free{n})), m) == S.zero_if(S.same(m, n), S.count(OState.St.busy(s), m)) : Nat})

law optchat_wait_keeps_needed:
  for +s: OState.St
  for +m: ONode.Node
  {OQueue.St.wait(s) == S.with_busy(s, OState.St.busy(OQueue.St.wait(s))) : OState.St} & ({S.copies(OState.St.busy(OQueue.St.wait(s)), m) == S.zero_if(Bool.not(Bool.and(S.member(OState.St.view(s), m), Bool.not(OInfo.Info.built(OState.St.info(s), m)))), S.copies(OState.St.busy(s), m)) : Nat} & {Nat.add(S.copies(OQueue.St.held(s), m), S.copies(OState.St.busy(OQueue.St.wait(s)), m)) == S.copies(OState.St.busy(s), m) : Nat})

law optchat_info_set_get:
  for +ts: List<&2, OInfo.Trie>
  for +n: ONode.Node
  for +z: Nat
  for +m: ONode.Node
  {OInfo.Info.get(OInfo.Info.set(OInfo.Lvls{ts}, n, z), m) == S.info_after(n, z, m, OInfo.Info.get(OInfo.Lvls{ts}, m)) : Maybe<&2, Nat>}

law optchat_info_empty:
  for +m: ONode.Node
  {OInfo.Info.get(OInfo.Info.empty(), m) == None{} : Maybe<&2, Nat>}

law optchat_fit_chain:
  for +m: OFit.Age
  for +t: List<&2, Bool>
  for +budget: Nat
  for +ph: Nat
  for +info: OInfo.Info
  for +v: List<&2, ONode.Node>
  S.Chain(m, t, info, budget, ph, v, Pair.fst(List<&2, ONode.Node>, List<&2, ONode.Node>, OFit.fit(m, t, budget, ph, info, v)), Pair.snd(List<&2, ONode.Node>, List<&2, ONode.Node>, OFit.fit(m, t, budget, ph, info, v)))

law optchat_message_counts:
  for +cfg: OState.Cfg
  for +s: OState.St
  {OBits.Bits.val(OState.St.t(oc_after(cfg, s, OState.Msg{}))) == 1n+OBits.Bits.val(OState.St.t(s)) : Nat} & ({OState.St.info(oc_after(cfg, s, OState.Msg{})) == OState.St.info(s) : OInfo.Info} & ({OState.St.ready(oc_after(cfg, s, OState.Msg{})) == OState.St.ready(s) : List<&2, ONode.Node>} & {OState.St.busy(oc_after(cfg, s, OState.Msg{})) == OState.St.busy(s) : List<&2, ONode.Node>}))

law optchat_message_quiet:
  for +cfg: OState.Cfg
  for +s: OState.St
  for quiet: {S.batch(cfg, s) == False{} : Bool}
  {oc_merged(cfg, s, OState.Msg{}) == Nil{} : List<&2, ONode.Node>} & ({OState.St.view(oc_after(cfg, s, OState.Msg{})) == S.grown(s) : List<&2, ONode.Node>} & ({OState.St.shrink(oc_after(cfg, s, OState.Msg{})) == False{} : Bool} & S.Saw(cfg, OState.St.t(oc_after(cfg, s, OState.Msg{})), OState.St.info(s), S.cgrown(s), OState.St.cview(oc_after(cfg, s, OState.Msg{})))))

law optchat_message_batch:
  for +cfg: OState.Cfg
  for +s: OState.St
  for runs: {S.batch(cfg, s) == True{} : Bool}
  S.Chain(OFit.Last{}, OState.St.t(oc_after(cfg, s, OState.Msg{})), OState.St.info(s), OState.Cfg.floor(cfg), OState.Cfg.ph(cfg), S.grown(s), oc_merged(cfg, s, OState.Msg{}), OState.St.view(oc_after(cfg, s, OState.Msg{}))) & ({OState.St.shrink(oc_after(cfg, s, OState.Msg{})) == Nat.is_gt(S.vsize(OState.Cfg.ph(cfg), OState.St.info(s), OState.St.view(oc_after(cfg, s, OState.Msg{}))), OState.Cfg.floor(cfg)) : Bool} & S.Restart(oc_merged(cfg, s, OState.Msg{}), cfg, OState.St.t(oc_after(cfg, s, OState.Msg{})), OState.St.info(s), OState.St.view(oc_after(cfg, s, OState.Msg{})), S.cgrown(s), OState.St.cview(oc_after(cfg, s, OState.Msg{}))))

law optchat_sibling:
  for +n: ONode.Node
  {S.lvl(ONode.Node.sibling(n)) == S.lvl(n) : Nat} & {S.idx(ONode.Node.sibling(n)) == S.other(S.idx(n)) : Nat}

law optchat_build_notes:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +n: ONode.Node
  for +size: Nat
  for +m: ONode.Node
  for map: {S.is_map(OState.St.info(s)) == True{} : Bool}
  {oc_merged(cfg, s, OState.Build{n, size}) == Nil{} : List<&2, ONode.Node>} & ({OState.St.t(oc_after(cfg, s, OState.Build{n, size})) == OState.St.t(s) : List<&2, Bool>} & ({OState.St.view(oc_after(cfg, s, OState.Build{n, size})) == OState.St.view(s) : List<&2, ONode.Node>} & ({OState.St.shrink(oc_after(cfg, s, OState.Build{n, size})) == OState.St.shrink(s) : Bool} & ({OInfo.Info.get(OState.St.info(oc_after(cfg, s, OState.Build{n, size})), m) == S.info_after(n, size, m, OInfo.Info.get(OState.St.info(s), m)) : Maybe<&2, Nat>} & ({S.count(OState.St.busy(oc_after(cfg, s, OState.Build{n, size})), m) == S.zero_if(S.same(m, n), S.count(OState.St.busy(s), m)) : Nat} & S.Saw(cfg, OState.St.t(s), OState.St.info(oc_after(cfg, s, OState.Build{n, size})), OState.St.cview(s), OState.St.cview(oc_after(cfg, s, OState.Build{n, size}))))))))

law optchat_build_ready:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +n: ONode.Node
  for +size: Nat
  for +p: ONode.Node
  {S.member(OState.St.ready(oc_after(cfg, s, OState.Build{n, size})), p) == Bool.or(Bool.and(S.member(OState.St.ready(s), p), Bool.not(S.same(p, n))), Bool.and(S.same(p, S.parent(n)), Bool.and(OInfo.Info.built(OState.St.info(oc_after(cfg, s, OState.Build{n, size})), ONode.Node.sibling(n)), Bool.not(OInfo.Info.built(OState.St.info(oc_after(cfg, s, OState.Build{n, size})), S.parent(n)))))) : Bool}

law optchat_build_ready_sorted:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +n: ONode.Node
  for +size: Nat
  for sorted: {S.Sorted(OState.St.ready(s)) == True{} : Bool}
  {S.Sorted(OState.St.ready(oc_after(cfg, s, OState.Build{n, size}))) == True{} : Bool}
