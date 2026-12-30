import Base
import ../bend/compactor.bend as C
import ../bend/ffi_optchat.bend as FOc
import ../bend/optchat/bits.bend as OBits
import ../bend/optchat/ctx.bend as OCtx
import ../bend/optchat/fit.bend as OFit
import ../bend/optchat/info.bend as OInfo
import ../bend/optchat/node.bend as ONode
import ../bend/optchat/push.bend as OPush
import ../bend/optchat/queue.bend as OQueue
import ../bend/optchat/state.bend as OState
import ../bend/optchat/step.bend as OStep
import ../spec/memory/optchat.bend as S
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law view_covers:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  S.Tiles(0n, S.view.of(cfg, evs), S.total.of(cfg, evs))

law cview_covers:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  S.Tiles(0n, S.cview.of(cfg, evs), S.total.of(cfg, evs))

law merge_is_one_pair:
  for +info: OInfo.Info
  for +v: List<&2, ONode.Node>
  for +a: ONode.Node
  Or({OFit.merge(info, v, a) == v : List<&2, ONode.Node>}, S.Merged(info, v, OFit.merge(info, v, a)))

law merge_covers:
  for +info: OInfo.Info
  for +s: Nat
  for +v: List<&2, ONode.Node>
  for +w: List<&2, ONode.Node>
  for +e: Nat
  for tiles: S.Tiles(s, v, e)
  for merged: S.Merged(info, v, w)
  S.Tiles(s, w, e)

law push_agrees_always:
  for n: Nat
  {OPush.agree(OFit.Last{}, n) == True{} : Bool}

law fit_reaches_budget:
  for +m: OFit.Age
  for +t: List<&2, Bool>
  for +budget: Nat
  for +ph: Nat
  for +info: OInfo.Info
  for +v: List<&2, ONode.Node>
  Or({Nat.is_le(OFit.view_size(ph, info, OFit.fit.view(m, t, budget, ph, info, v)), budget) == True{} : Bool}, {S.can_merge(info, OFit.fit.view(m, t, budget, ph, info, v)) == False{} : Bool})

law fit_merges_built:
  for +m: OFit.Age
  for +t: List<&2, Bool>
  for +budget: Nat
  for +ph: Nat
  for +info: OInfo.Info
  for +v: List<&2, ONode.Node>
  S.Built(info, Pair.fst(List<&2, ONode.Node>, List<&2, ONode.Node>, OFit.fit(m, t, budget, ph, info, v)))

law view_summarized:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  S.Summarized(OState.St.info(OStep.run(cfg, evs)), S.view.of(cfg, evs))

law cview_summarized:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  S.Summarized(OState.St.info(OStep.run(cfg, evs)), S.cview.of(cfg, evs))

law last_merges_8_9:
  {OFit.fit.view(OFit.Last{}, S.ten(), 3n, 0n, OInfo.All{1n}, S.view10()) == [ONode.Node{2n, []}, ONode.Node{2n, [True{}]}, ONode.Node{1n, [False{}, False{}, True{}]}] : List<&2, ONode.Node>}

law first_merges_0_7:
  {OFit.fit.view(OFit.First{}, S.ten(), 3n, 0n, OInfo.All{1n}, S.view10()) == [ONode.Node{3n, []}, ONode.Node{0n, [False{}, False{}, False{}, True{}]}, ONode.Node{0n, [True{}, False{}, False{}, True{}]}] : List<&2, ONode.Node>}

law first_is_not_last:
  {OFit.fit.view(OFit.First{}, S.ten(), 3n, 0n, OInfo.All{1n}, S.view10()) != OFit.fit.view(OFit.Last{}, S.ten(), 3n, 0n, OInfo.All{1n}, S.view10()) : List<&2, ONode.Node>}

law first_leaves_push:
  {OPush.agree(OFit.First{}, 11n) == False{} : Bool}

law context_is_prefix:
  for +s: OState.St
  for +n: ONode.Node
  S.Prefix(OCtx.ctx(s, n), OState.St.cview(s))

law need_progress:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  for room: {Nat.is_lt(List.length(&2, ONode.Node, OState.St.busy(OStep.run(cfg, evs))), OState.Cfg.jobs(cfg)) == True{} : Bool}
  for idle: {C.idle(OState.St.info(OStep.run(cfg, evs)), OState.St.view(OStep.run(cfg, evs)), OState.St.busy(OStep.run(cfg, evs))) == True{} : Bool}
  {OBits.Nat.is_pos(List.length(&2, ONode.Node, OQueue.cands.need(cfg, OStep.run(cfg, evs)))) == True{} : Bool}

law due_starts_before:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +due: Nat
  {S.starts_before(due, OQueue.cands.due(cfg, s, due)) == True{} : Bool} & {S.starts_before(due, OQueue.cands.need.due(cfg, s, due)) == True{} : Bool}

law need_progress_due:
  for +cfg: OState.Cfg
  for +evs: List<&2, OState.Ev>
  for +due: Nat
  for room: {Nat.is_lt(List.length(&2, ONode.Node, OState.St.busy(OStep.run(cfg, evs))), OState.Cfg.jobs(cfg)) == True{} : Bool}
  for idle: {C.idle(OState.St.info(OStep.run(cfg, evs)), OQueue.lines.before(due, OState.St.view(OStep.run(cfg, evs))), OState.St.busy(OStep.run(cfg, evs))) == True{} : Bool}
  {OBits.Nat.is_pos(List.length(&2, ONode.Node, OQueue.cands.need.due(cfg, OStep.run(cfg, evs), due))) == True{} : Bool}

law due_keeps_all:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +due: Nat
  for lines: {S.starts_before(due, OState.St.view(s)) == True{} : Bool}
  for merges: {S.starts_before(due, OState.St.ready(s)) == True{} : Bool}
  {OQueue.cands.due(cfg, s, due) == OQueue.cands(cfg, s) : List<&2, ONode.Node>} & {OQueue.cands.need.due(cfg, s, due) == OQueue.cands.need(cfg, s) : List<&2, ONode.Node>}

def oc_spell_node(n: ONode.Node, rest: String) -> String:
  match n:
    case ONode.Node{l, i}:
      Wr.put_nat(l, Wr.put_nat(OBits.Bits.val(i), rest))

def oc_spell_nodes.items(ns: List<&2, ONode.Node>, rest: String) -> String:
  match ns:
    case Nil{}:
      rest
    case n <> t:
      oc_spell_node(n, oc_spell_nodes.items(t, rest))

def oc_spell_nodes(+ns: List<&2, ONode.Node>, rest: String) -> String:
  Wr.put_nat(List.length(&2, ONode.Node, ns), oc_spell_nodes.items(ns, rest))

def oc_spell_lk(l: Nat, k: Nat, rest: String) -> String:
  Wr.put_nat(l, Wr.put_nat(k, rest))

def oc_spell(q: FOc.Q) -> String:
  match q:
    case FOc.QMsg{}:
      Wr.put_nat(0n, "")
    case FOc.QBuilt{l, k, z}:
      Wr.put_nat(1n, oc_spell_lk(l, k, Wr.put_nat(z, "")))
    case FOc.QStart{l, k}:
      Wr.put_nat(2n, oc_spell_lk(l, k, ""))
    case FOc.QFree{l, k}:
      Wr.put_nat(3n, oc_spell_lk(l, k, ""))
    case FOc.QWait{}:
      Wr.put_nat(4n, "")
    case FOc.QCands{d}:
      Wr.put_nat(5n, Wr.put_nat(d, ""))
    case FOc.QNeed{d}:
      Wr.put_nat(6n, Wr.put_nat(d, ""))
    case FOc.QCtx{l, k}:
      Wr.put_nat(7n, oc_spell_lk(l, k, ""))
    case FOc.QBusy{}:
      Wr.put_nat(8n, "")

def oc_fits(q: FOc.Q) -> Bool:
  match q:
    case FOc.QMsg{}:
      True{}
    case FOc.QBuilt{l, k, z}:
      Bool.and(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(z)))
    case FOc.QStart{l, k}:
      Bool.and(LawsBase.wire_fits(l), LawsBase.wire_fits(k))
    case FOc.QFree{l, k}:
      Bool.and(LawsBase.wire_fits(l), LawsBase.wire_fits(k))
    case FOc.QWait{}:
      True{}
    case FOc.QCands{d}:
      LawsBase.wire_fits(d)
    case FOc.QNeed{d}:
      LawsBase.wire_fits(d)
    case FOc.QCtx{l, k}:
      Bool.and(LawsBase.wire_fits(l), LawsBase.wire_fits(k))
    case FOc.QBusy{}:
      True{}

def oc_spell_gots.items(bs: List<&2, FOc.Got>, rest: String) -> String:
  match bs:
    case Nil{}:
      rest
    case FOc.Got{l, k, z} <> t:
      oc_spell_lk(l, k, Wr.put_nat(z, oc_spell_gots.items(t, rest)))

def oc_spell_lines.items(vs: List<&2, FOc.Line>, rest: String) -> String:
  match vs:
    case Nil{}:
      rest
    case FOc.Line{l, k} <> t:
      oc_spell_lk(l, k, oc_spell_lines.items(t, rest))

def oc_spell_open(o: FOc.Open) -> String:
  match o:
    case FOc.Open{c, t, +bs, +vs, sh, m}:
      match c:
        case OState.Cfg{ph, ce, fl, cc, cf, j}:
          Wr.put_nat(ph, Wr.put_nat(ce, Wr.put_nat(fl, Wr.put_nat(cc, Wr.put_nat(cf, Wr.put_nat(j, Wr.put_nat(t, Wr.put_nat(List.length(&2, FOc.Got, bs), oc_spell_gots.items(bs, Wr.put_nat(List.length(&2, FOc.Line, vs), oc_spell_lines.items(vs, Wr.put_bool(sh, Wr.put_bool(m, "")))))))))))))

def oc_gots_fit(bs: List<&2, FOc.Got>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case FOc.Got{l, k, z} <> t:
      Bool.and(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(z), oc_gots_fit(t))))

def oc_lines_fit(vs: List<&2, FOc.Line>) -> Bool:
  match vs:
    case Nil{}:
      True{}
    case FOc.Line{l, k} <> t:
      Bool.and(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(k), oc_lines_fit(t)))

def oc_open_fits(o: FOc.Open) -> Bool:
  match o:
    case FOc.Open{c, t, +bs, +vs, sh, m}:
      match c:
        case OState.Cfg{ph, ce, fl, cc, cf, j}:
          Bool.and(LawsBase.wire_nats_fit([ph, ce, fl, cc, cf, j, t, List.length(&2, FOc.Got, bs), List.length(&2, FOc.Line, vs)]), Bool.and(oc_gots_fit(bs), oc_lines_fit(vs)))

def oc_state(r: FOc.St & String) -> FOc.St:
  (s, x) = r
  s

def oc_reply_of(r: FOc.St & String) -> String:
  (s, x) = r
  x

def oc_node(l: Nat, k: Nat) -> ONode.Node:
  ONode.Node{l, OBits.Bits.of(k)}

def oc_spell_batch(ran: Bool, merged: List<&2, ONode.Node>, +s: OState.St) -> String:
  match ran:
    case False{}:
      Wr.put_nat(0n, "")
    case True{}:
      Wr.put_nat(1n, oc_spell_nodes(merged, oc_spell_nodes(OState.St.view(s), Wr.put_bool(OState.St.shrink(s), ""))))

def oc_next(+cfg: OState.Cfg, +s: OState.St, q: FOc.Q) -> OState.St:
  match q:
    case FOc.QMsg{}:
      Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Msg{}))
    case FOc.QBuilt{l, k, z}:
      Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Build{oc_node(l, k), z}))
    case FOc.QStart{l, k}:
      Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Start{oc_node(l, k)}))
    case FOc.QFree{l, k}:
      Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Free{oc_node(l, k)}))
    case FOc.QWait{}:
      OQueue.St.wait(s)
    case FOc.QCands{d}:
      s
    case FOc.QNeed{d}:
      s
    case FOc.QCtx{l, k}:
      s
    case FOc.QBusy{}:
      s

def oc_reply(+cfg: OState.Cfg, +s: OState.St, q: FOc.Q) -> String:
  match q:
    case FOc.QMsg{}:
      oc_spell_batch(S.batch(cfg, s), Pair.snd(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Msg{})), Pair.fst(OState.St, List<&2, ONode.Node>, OStep.step(cfg, s, OState.Msg{})))
    case FOc.QBuilt{l, k, z}:
      Wr.put_nat(0n, "")
    case FOc.QStart{l, k}:
      Wr.put_nat(0n, "")
    case FOc.QFree{l, k}:
      Wr.put_nat(0n, "")
    case FOc.QWait{}:
      oc_spell_nodes(OQueue.St.held(s), "")
    case FOc.QCands{d}:
      oc_spell_nodes(OQueue.cands.due(cfg, s, d), "")
    case FOc.QNeed{d}:
      oc_spell_nodes(OQueue.cands.need.due(cfg, s, d), "")
    case FOc.QCtx{l, k}:
      oc_spell_nodes(OCtx.ctx(s, oc_node(l, k)), "")
    case FOc.QBusy{}:
      Wr.put_nat(List.length(&2, ONode.Node, OState.St.busy(s)), "")

def oc_info(bs: List<&2, FOc.Got>, info: OInfo.Info) -> OInfo.Info:
  match bs:
    case Nil{}:
      info
    case FOc.Got{l, k, z} <> rest:
      oc_info(rest, OInfo.Info.set(info, oc_node(l, k), z))

def oc_lines(vs: List<&2, FOc.Line>) -> List<&2, ONode.Node>:
  match vs:
    case Nil{}:
      Nil{}
    case FOc.Line{l, k} <> rest:
      oc_node(l, k) <> oc_lines(rest)

law optchat_entry_answers:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +q: FOc.Q
  for fits: {oc_fits(q) == True{} : Bool}
  {FOc.step(FOc.Live{cfg, s}, oc_spell(q)) == (FOc.Live{cfg, oc_next(cfg, s, q)}, oc_reply(cfg, s, q)) : FOc.St & String}

def oc_replies(qs: List<&2, FOc.Q>, +st: FOc.St) -> List<&2, String>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> rest:
      oc_reply_of(FOc.step(st, oc_spell(q))) <> oc_replies(rest, oc_state(FOc.step(st, oc_spell(q))))

def oc_spec(qs: List<&2, FOc.Q>, +cfg: OState.Cfg, +s: OState.St) -> List<&2, String>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> rest:
      oc_reply(cfg, s, q) <> oc_spec(rest, cfg, oc_next(cfg, s, q))

def oc_all_fit(qs: List<&2, FOc.Q>) -> Bool:
  match qs:
    case Nil{}:
      True{}
    case q <> rest:
      Bool.and(oc_fits(q), oc_all_fit(rest))

def oc_cfg(o: FOc.Open) -> OState.Cfg:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      c

def oc_t(o: FOc.Open) -> Nat:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      t

def oc_built(o: FOc.Open) -> List<&2, FOc.Got>:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      bs

def oc_view(o: FOc.Open) -> List<&2, FOc.Line>:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      vs

def oc_chat(st: FOc.St) -> OState.St:
  match st:
    case FOc.Live{c, s}:
      s
    case FOc.Refused{}:
      OState.St.empty()

law optchat_step_is_model:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +qs: List<&2, FOc.Q>
  for fits: {oc_all_fit(qs) == True{} : Bool}
  {oc_replies(qs, FOc.Live{cfg, s}) == oc_spec(qs, cfg, s) : List<&2, String>}

def oc_shrink(o: FOc.Open) -> Bool:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      sh

def oc_missed(o: FOc.Open) -> Bool:
  match o:
    case FOc.Open{c, t, bs, vs, sh, m}:
      m

def oc_size.pick(later: Maybe<&2, Nat>, here: Bool, z: Nat) -> Maybe<&2, Nat>:
  match later:
    case None{}:
      match here:
        case True{}:
          Some{z}
        case False{}:
          None{}
    case Some{x}:
      Some{x}

def oc_size(bs: List<&2, FOc.Got>, +l: Nat, +k: Nat) -> Maybe<&2, Nat>:
  match bs:
    case Nil{}:
      None{}
    case FOc.Got{l2, k2, z} <> rest:
      oc_size.pick(oc_size(rest, l, k), Bool.and(Nat.is_eq(l2, l), Nat.is_eq(k2, k)), z)

def oc_loaded(+o: FOc.Open, +st: FOc.St, +l: Nat, +k: Nat) -> Type:
  ({st == FOc.Live{oc_cfg(o), oc_chat(st)} : FOc.St} & ({OBits.Bits.val(OState.St.t(oc_chat(st))) == oc_t(o) : Nat} & ({S.Bits.canon(OState.St.t(oc_chat(st))) == True{} : Bool} & ({OInfo.Info.get(OState.St.info(oc_chat(st)), oc_node(l, k)) == oc_size(oc_built(o), l, k) : Maybe<&2, Nat>} & {OState.St.busy(oc_chat(st)) == Nil{} : List<&2, ONode.Node>}))))

def oc_opened.view(missed: Bool, +o: FOc.Open, +s: OState.St, +reply: String) -> Type:
  match missed:
    case False{}:
      ({OState.St.view(s) == oc_lines(oc_view(o)) : List<&2, ONode.Node>} & ({OState.St.shrink(s) == oc_shrink(o) : Bool} & {reply == Wr.put_nat(0n, "") : String}))
    case True{}:
      &ms: List<&2, ONode.Node> -> (S.Chain(OFit.Last{}, OState.St.t(s), OState.St.info(s), OState.Cfg.floor(oc_cfg(o)), OState.Cfg.ph(oc_cfg(o)), oc_lines(oc_view(o)), ms, OState.St.view(s)) & ({OState.St.shrink(s) == Nat.is_gt(S.vsize(OState.Cfg.ph(oc_cfg(o)), OState.St.info(s), OState.St.view(s)), OState.Cfg.floor(oc_cfg(o))) : Bool} & {reply == oc_spell_batch(True{}, ms, s) : String}))

def oc_opened(+o: FOc.Open, +st: FOc.St, +reply: String) -> Type:
  oc_opened.view(oc_missed(o), o, oc_chat(st), reply) & S.Fitted(OFit.Last{}, OState.St.t(oc_chat(st)), OState.St.info(oc_chat(st)), OState.Cfg.cfloor(oc_cfg(o)), OState.Cfg.ph(oc_cfg(o)), OState.St.view(oc_chat(st)), OState.St.cview(oc_chat(st)))

law optchat_open_loads:
  for +o: FOc.Open
  for +l: Nat
  for +k: Nat
  for fits: {oc_open_fits(o) == True{} : Bool}
  oc_loaded(o, oc_state(FOc.open(oc_spell_open(o))), l, k) & oc_opened(o, oc_state(FOc.open(oc_spell_open(o))), oc_reply_of(FOc.open(oc_spell_open(o))))

def oc_pair_of(+info: OInfo.Info, bs: List<&2, FOc.Got>, +p: ONode.Node) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case FOc.Got{+l, +k, z} <> rest:
      Bool.or(Bool.and(ONode.Node.eq(ONode.Node.parent(oc_node(l, k)), p), Bool.and(OInfo.Info.built(info, ONode.Node.sibling(oc_node(l, k))), Bool.not(OInfo.Info.built(info, ONode.Node.parent(oc_node(l, k)))))), oc_pair_of(info, rest, p))

law optchat_open_ready:
  for +o: FOc.Open
  for +p: ONode.Node
  for fits: {oc_open_fits(o) == True{} : Bool}
  {ONode.Nodes.has(OState.St.ready(oc_chat(oc_state(FOc.open(oc_spell_open(o))))), p) == oc_pair_of(oc_info(oc_built(o), OInfo.Info.empty()), oc_built(o), p) : Bool}

def oc_feed(xs: List<&2, String>, st: FOc.St) -> FOc.St:
  match xs:
    case Nil{}:
      st
    case x <> rest:
      oc_feed(rest, oc_state(FOc.step(st, x)))

def oc_tiles(vs: List<&2, FOc.Line>, +s: Nat, +e: Nat) -> Bool:
  match vs:
    case Nil{}:
      Nat.is_eq(s, e)
    case FOc.Line{+l, +k} <> rest:
      Bool.and(Nat.is_eq(OBits.shl(l, k), s), oc_tiles(rest, Nat.add(s, OBits.pow2(l)), e))

def oc_covers(st: FOc.St) -> Type:
  match st:
    case FOc.Live{c, s}:
      S.Tiles(0n, OState.St.view(s), OBits.Bits.val(OState.St.t(s))) & S.Tiles(0n, OState.St.cview(s), OBits.Bits.val(OState.St.t(s)))
    case FOc.Refused{}:
      Unit

law optchat_entry_covers:
  for +o: FOc.Open
  for +xs: List<&2, String>
  for fits: {oc_open_fits(o) == True{} : Bool}
  for tiles: {oc_tiles(oc_view(o), 0n, oc_t(o)) == True{} : Bool}
  oc_covers(oc_feed(xs, oc_state(FOc.open(oc_spell_open(o)))))

law optchat_bits_of:
  for +n: Nat
  {OBits.Bits.val(OBits.Bits.of(n)) == n : Nat} & {S.Bits.canon(OBits.Bits.of(n)) == True{} : Bool}

def oc_spelled(+i: String) -> Type:
  &q: FOc.Q -> ({oc_spell(q) == i : String} & {oc_fits(q) == True{} : Bool})

law optchat_entry_spelled_or_refused:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +i: String
  oc_spelled(i) | {FOc.step(FOc.Live{cfg, s}, i) == (FOc.Live{cfg, s}, Wr.err("optchat: malformed event")) : FOc.St & String}

def oc_open_spelled(+i: String) -> Type:
  &o: FOc.Open -> ({oc_spell_open(o) == i : String} & {oc_open_fits(o) == True{} : Bool})

law optchat_open_spelled_or_refused:
  for +i: String
  oc_open_spelled(i) | {FOc.open(i) == (FOc.Refused{}, Wr.err("optchat: malformed open")) : FOc.St & String}

def oc_answers(xs: List<&2, String>, +st: FOc.St) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      oc_reply_of(FOc.step(st, x)) <> oc_answers(rest, oc_state(FOc.step(st, x)))

def oc_small() -> String:
  "1,3,2,3,1,2,2,2,0,0,1,0,1,1,2,0,0,0,1,FF"

law optchat_entry_example:
  {[oc_reply_of(FOc.open(oc_small())), oc_reply_of(FOc.open("x")), oc_reply_of(FOc.step(oc_state(FOc.open("x")), "0,"))] == ["0,", SCon{'E', SCon{' ', "optchat: malformed open"}}, SCon{'E', SCon{' ', "optchat: the open was refused"}}] : List<&2, String>} & {oc_answers(["5,0,", "5,2,", "6,2,", "2,1,0,", "8,", "4,", "8,", "1,1,0,1,", "0,", "0,", "7,0,3,", "9,", "5,", "0,x"], oc_state(FOc.open(oc_small()))) == ["0,", "1,1,0,", "0,", "0,", "1,", "1,1,0,", "0,", "0,", "0,", "1,1,1,0,3,1,0,0,2,0,3,T", "1,1,0,", SCon{'E', SCon{' ', "optchat: malformed event"}}, SCon{'E', SCon{' ', "optchat: malformed event"}}, SCon{'E', SCon{' ', "optchat: malformed event"}}] : List<&2, String>}

law optchat_entry_shut:
  for +i: String
  {FOc.step(FOc.Refused{}, i) == (FOc.Refused{}, SCon{'E', SCon{' ', "optchat: the open was refused"}}) : FOc.St & String}
