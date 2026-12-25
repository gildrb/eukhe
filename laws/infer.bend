import Base
import ../bend/effort.bend as Ef
import ../bend/facts.bend as Fx
import ../bend/ffi_infer.bend as FIn
import ../bend/infer.bend as If
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law quirk_unknown_when_none:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for none: {If.any_at(rs, q, d, 0n) == False{} : Bool}
  {If.lookup(rs, q, d) == If.Unknown{} : If.Ans}

def rb.known(a: If.Ans) -> Bool:
  match a:
    case If.Known{v}:
      True{}
    case If.Unknown{}:
      False{}

law quirk_known_when_some:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for some: {If.any_at(rs, q, d, 0n) == True{} : Bool}
  {rb.known(If.lookup(rs, q, d)) == True{} : Bool}

law quirk_highest_wins:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +r: If.Rule
  for +post: List<&2, If.Rule>
  for +q: If.Query
  for ok: {If.compiles(known, List.append(&2, If.Rule, pre, r <> post)) == True{} : Bool}
  for hit: {If.applies(q, r) == True{} : Bool}
  for top: {If.any_at(List.append(&2, If.Rule, pre, r <> post), q, If.Rule.dir(r), 1n+If.Rule.rank(r)) == False{} : Bool}
  {If.lookup(List.append(&2, If.Rule, pre, r <> post), q, If.Rule.dir(r)) == If.Known{If.Rule.val(r)} : If.Ans}

law quirk_order_free:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +a: If.Rule
  for +b: If.Rule
  for +post: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for ok: {If.compiles(known, List.append(&2, If.Rule, pre, a <> b <> post)) == True{} : Bool}
  {If.lookup(List.append(&2, If.Rule, pre, b <> a <> post), q, d) == If.lookup(List.append(&2, If.Rule, pre, a <> b <> post), q, d) : If.Ans}

law quirk_compile_order_free:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +a: If.Rule
  for +b: If.Rule
  for +post: List<&2, If.Rule>
  {If.compiles(known, List.append(&2, If.Rule, pre, b <> a <> post)) == If.compiles(known, List.append(&2, If.Rule, pre, a <> b <> post)) : Bool}

def rb.has(ks: List<&2, Nat>, +d: Nat) -> Bool:
  match ks:
    case Nil{}:
      False{}
    case k <> rest:
      Bool.or(Nat.is_eq(k, d), rb.has(rest, d))

def rb.all_known(+ks: List<&2, Nat>, rs: List<&2, If.Rule>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case +r <> rest:
      Bool.and(rb.has(ks, If.Rule.dir(r)), rb.all_known(ks, rest))

def rb.same_layer(a: If.Lay, b: If.Lay) -> Bool:
  match a b:
    case If.Fam{} If.Fam{}:
      True{}
    case If.Fam{} If.Mod{}:
      False{}
    case If.Fam{} If.Host{}:
      False{}
    case If.Mod{} If.Fam{}:
      False{}
    case If.Mod{} If.Mod{}:
      True{}
    case If.Mod{} If.Host{}:
      False{}
    case If.Host{} If.Fam{}:
      False{}
    case If.Host{} If.Mod{}:
      False{}
    case If.Host{} If.Host{}:
      True{}

def rb.clash(a: If.Rule, b: If.Rule) -> Bool:
  match a b:
    case If.Rule{la, ta, da, va} If.Rule{lb, tb, db, vb}:
      Bool.and(rb.same_layer(la, lb), Bool.and(Nat.is_eq(ta, tb), Bool.and(Nat.is_eq(da, db), Bool.not(Nat.is_eq(va, vb)))))

def rb.calm(+r: If.Rule, rs: List<&2, If.Rule>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case +s <> rest:
      Bool.and(Bool.not(rb.clash(r, s)), rb.calm(r, rest))

def rb.calm_all(xs: List<&2, If.Rule>, +rs: List<&2, If.Rule>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      Bool.and(rb.calm(x, rs), rb.calm_all(rest, rs))

law quirk_unknown_rejected:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +r: If.Rule
  for +post: List<&2, If.Rule>
  for bad: {rb.has(known, If.Rule.dir(r)) == False{} : Bool}
  {If.compiles(known, List.append(&2, If.Rule, pre, r <> post)) == False{} : Bool}

law quirk_clash_rejected:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +a: If.Rule
  for +mid: List<&2, If.Rule>
  for +b: If.Rule
  for +post: List<&2, If.Rule>
  for both: {rb.clash(a, b) == True{} : Bool}
  {If.compiles(known, List.append(&2, If.Rule, pre, a <> List.append(&2, If.Rule, mid, b <> post))) == False{} : Bool}

law quirk_valid_rulebook_compiles:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for kn: {rb.all_known(known, rs) == True{} : Bool}
  for calm: {rb.calm_all(rs, rs) == True{} : Bool}
  {If.compiles(known, rs) == True{} : Bool}

law force_bounded:
  for +r: Nat
  for +replies: List<&2, Bool>
  for +sup: Bool
  for +free: Bool
  {Nat.is_le(List.length(&2, If.Try, Pair.fst(List<&2, If.Try>, If.Forced, If.force(r, replies, sup, free))), 1n+r) == True{} : Bool}

law force_first_flag:
  for +r: Nat
  for +replies: List<&2, Bool>
  for +sup: Bool
  for +free: Bool
  {List.head(&2, If.Try, Pair.fst(List<&2, If.Try>, If.Forced, If.force(r, replies, sup, free))) == Some{If.Try{Bool.and(sup, free)}} : Maybe<&2, If.Try>}

law force_retry_flag:
  for +r: Nat
  for +replies: List<&2, Bool>
  for +sup: Bool
  for +free: Bool
  {If.flags(List.drop(&2, If.Try, Pair.fst(List<&2, If.Try>, If.Forced, If.force(r, replies, sup, free)), 1n), sup) == True{} : Bool}

law force_reports:
  for +r: Nat
  for +replies: List<&2, Bool>
  for +sup: Bool
  for +free: Bool
  {If.Forced.called(Pair.snd(List<&2, If.Try>, If.Forced, If.force(r, replies, sup, free))) == If.called_within(1n+r, replies) : Bool}

law strict_within_cap:
  for +cap: Nat
  for +ts: List<&2, If.ToolPrio>
  {Nat.is_le(List.length(&2, If.ToolPrio, Pair.fst(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(Some{cap}, ts))), cap) == True{} : Bool}

law strict_keeps_every_tool:
  for +cap: Nat
  for +ts: List<&2, If.ToolPrio>
  for +i: Nat
  {Nat.add(If.count(Pair.fst(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(Some{cap}, ts)), i), If.count(Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(Some{cap}, ts)), i)) == If.count(ts, i) : Nat}

law strict_by_priority:
  for +cap: Nat
  for +ts: List<&2, If.ToolPrio>
  {If.dominates(Pair.fst(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(Some{cap}, ts)), Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(Some{cap}, ts))) == True{} : Bool}

def strict.ids(ts: List<&2, If.ToolPrio>) -> List<&2, Nat>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      If.ToolPrio.id(t) <> strict.ids(rest)

def plan.none_needed(ids: List<&2, Nat>, +need: List<&2, Nat>) -> Bool:
  match ids:
    case Nil{}:
      True{}
    case i <> rest:
      Bool.and(Bool.not(If.elem(need, i)), plan.none_needed(rest, need))

law plan_fits_unless_forced:
  for cap: Maybe<&2, Nat>
  for +ts: List<&2, If.ToolPrio>
  for +need: List<&2, Nat>
  for calm: {plan.none_needed(strict.ids(Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(cap, ts))), need) == True{} : Bool}
  {If.plan(cap, ts, need) == If.Fits{strict.ids(Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(cap, ts)))} : If.Plan}

law plan_fits_only_unforced:
  for cap: Maybe<&2, Nat>
  for +ts: List<&2, If.ToolPrio>
  for +need: List<&2, Nat>
  for +ls: List<&2, Nat>
  for f: {If.plan(cap, ts, need) == If.Fits{ls} : If.Plan}
  {plan.none_needed(strict.ids(Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(cap, ts))), need) == True{} : Bool}

law plan_never_loosens_a_needed_tool:
  for cap: Maybe<&2, Nat>
  for +ts: List<&2, If.ToolPrio>
  for +need: List<&2, Nat>
  for +ls: List<&2, Nat>
  for +i: Nat
  for +f: {If.plan(cap, ts, need) == If.Fits{ls} : If.Plan}
  for +n: {If.elem(need, i) == True{} : Bool}
  {If.elem(ls, i) == False{} : Bool}

law plan_refusal_names_a_needed_loose_tool:
  for cap: Maybe<&2, Nat>
  for +ts: List<&2, If.ToolPrio>
  for +need: List<&2, Nat>
  for +i: Nat
  for o: {If.plan(cap, ts, need) == If.Over{i} : If.Plan}
  {Bool.and(If.elem(need, i), If.elem(strict.ids(Pair.snd(List<&2, If.ToolPrio>, List<&2, If.ToolPrio>, If.strict.of(cap, ts))), i)) == True{} : Bool}

law plan_example_over:
  {If.plan(Some{1n}, [If.ToolPrio{0n, 1n}, If.ToolPrio{1n, 3n}, If.ToolPrio{2n, 2n}], [0n, 2n]) == If.Over{2n} : If.Plan}

law plan_example_fits:
  {If.plan(Some{1n}, [If.ToolPrio{0n, 1n}, If.ToolPrio{1n, 3n}, If.ToolPrio{2n, 3n}], [1n]) == If.Fits{[2n, 0n]} : If.Plan}

law guard_cuts_repeats:
  for +xs: List<&2, Nat>
  for +k: Nat
  for rep: {If.repeats(xs, k) == True{} : Bool}
  {If.Cut.cut(If.guard(xs, k)) == True{} : Bool}

law guard_cuts_loops:
  for +xs: List<&2, Nat>
  for +k: Nat
  for lp: {If.loops(xs, k) == True{} : Bool}
  {If.Cut.cut(If.guard(xs, k)) == True{} : Bool}

law guard_keeps_others:
  for +xs: List<&2, Nat>
  for +k: Nat
  for calm: {If.loops(xs, k) == False{} : Bool}
  {If.guard(xs, k) == If.Whole{} : If.Cut}

law compact_starts_early:
  for +xs: List<&2, Nat>
  for +m: Nat
  for +lim: Nat
  for small: {Nat.is_le(m, lim) == True{} : Bool}
  for steps: {If.steps_le(xs, m, 0n) == True{} : Bool}
  {If.m.lt(If.first_at(xs, Nat.sub(lim, m), 0n), If.first_at(xs, 1n+lim, 0n)) == True{} : Bool}

def ladder.offers(e: Ef.Ent, listed: Bool) -> Bool:
  match e:
    case Ef.Wire{}:
      True{}
    case Ef.Null{}:
      False{}
    case Ef.Missing{}:
      listed

law quirk_ladder_explicit_decides:
  for +e: Ef.LvMap
  for +rule: Maybe<&2, Ef.LvMap>
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(If.lad.offered(True{}, Some{e}, rule, d), l) == ladder.offers(Ef.entry(l, e), Ef.has(If.Defaults.reasoning(d), l)) : Bool}

law quirk_ladder_rule_decides:
  for +m: Ef.LvMap
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(If.lad.offered(True{}, None{}, Some{m}, d), l) == ladder.offers(Ef.entry(l, m), Ef.has(If.Defaults.reasoning(d), l)) : Bool}

law quirk_ladder_default_decides:
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(If.lad.offered(True{}, None{}, None{}, d), l) == Ef.has(If.Defaults.reasoning(d), l) : Bool}

law quirk_ladder_shipped_is_s10:
  for r: Bool
  for +map: Ef.LvMap
  {If.lad.offered.of(r, map, If.lad.shipped()) == Ef.offered(Ef.Mdl{r, map}) : List<&2, Ef.Lv>}

law quirk_ladder_flag_reasons:
  for bm: Bool
  for ex: Maybe<&2, Ef.LvMap>
  {If.lad.reasons(True{}, bm, ex) == True{} : Bool}

law quirk_ladder_map_reasons:
  for f: Bool
  for +m: Ef.LvMap
  for +l: Ef.Lv
  for w: {Ef.entry(l, m) == Ef.Wire{} : Ef.Ent}
  {If.lad.reasons(f, True{}, Some{m}) == True{} : Bool}

law quirk_ladder_reasons_only_so:
  for bm: Bool
  for ex: Maybe<&2, Ef.LvMap>
  for ok: {If.lad.reasons(False{}, bm, ex) == True{} : Bool}
  exs m: Ef.LvMap
  exs l: Ef.Lv
  {(bm, (ex, Ef.entry(l, m))) == (True{}, (Some{m}, Ef.Wire{})) : Bool & (Maybe<&2, Ef.LvMap> & Ef.Ent)}

law quirk_ladder_map_reasons_example:
  {[If.lad.offered(If.lad.reasons(False{}, True{}, Some{Ef.LvMap{Ef.Null{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Wire{}, Ef.Missing{}}}), Some{Ef.LvMap{Ef.Null{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Wire{}, Ef.Missing{}}}, None{}, If.lad.shipped()), If.lad.offered(If.lad.reasons(False{}, True{}, Some{Ef.LvMap{Ef.Null{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}}}), Some{Ef.LvMap{Ef.Null{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}, Ef.Missing{}}}, None{}, If.lad.shipped())] == [[Ef.Minimal{}, Ef.Low{}, Ef.Medium{}, Ef.High{}, Ef.Xhigh{}], [Ef.Off{}]] : List<&2, List<&2, Ef.Lv>>}

def core_tool_fits(t: If.ToolPrio) -> Bool:
  match t:
    case If.ToolPrio{i, p}:
      Bool.and(LawsBase.wire_fits(i), LawsBase.wire_fits(p))

def core_tools_fit(ts: List<&2, If.ToolPrio>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case Con{t, u}:
      Bool.and(core_tool_fits(t), core_tools_fit(u))

def core_infer_fits(q: FIn.Req) -> Bool:
  match q:
    case FIn.Req{cap, +ts, +need}:
      Bool.and(LawsBase.core_mfits(cap), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, If.ToolPrio, ts)), core_tools_fit(ts)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, need)), LawsBase.wire_nats_fit(need))))

law core_infer_round_trip:
  for +q: FIn.Req
  for rest: String
  for h: {core_infer_fits(q) == True{} : Bool}
  {FIn.get_req(FIn.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FIn.Req>}

law core_infer_answers:
  for +cap: Maybe<&2, Nat>
  for +ts: List<&2, If.ToolPrio>
  for +need: List<&2, Nat>
  for h: {core_infer_fits(FIn.Req{cap, ts, need}) == True{} : Bool}
  {FIn.ffi(FIn.put_req(FIn.Req{cap, ts, need}, "")) == FIn.put_plan(If.plan(cap, ts, need), "") : String}

law core_infer_left_over:
  for +q: FIn.Req
  for c: Char
  for rest: String
  for h: {core_infer_fits(q) == True{} : Bool}
  {FIn.ffi(FIn.put_req(q, SCon{c, rest})) == Wr.err("strict plan request: input left over") : String}

law core_infer_req_example:
  {core_infer_fits(FIn.Req{Some{1n}, [If.ToolPrio{7n, 3n}, If.ToolPrio{9n, 0n}], [9n]}) == True{} : Bool} & {FIn.put_req(FIn.Req{Some{1n}, [If.ToolPrio{7n, 3n}, If.ToolPrio{9n, 0n}], [9n]}, "") == "1,1,2,7,3,9,0,1,9," : String}

law core_infer_reply_example:
  {FIn.put_plan(If.Fits{[3n, 1n]}, FIn.put_plan(If.Over{7n}, "")) == "0,2,3,1,1,7," : String}

law core_infer_malformed_example:
  {FIn.get_req("2,") == Wr.Bad{} : Wr.Dec<FIn.Req>} & {FIn.ffi("2,") == Wr.err("strict plan request: malformed") : String}

def core_infer_spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def core_infer_spell_tool(t: If.ToolPrio, rest: String) -> String:
  match t:
    case If.ToolPrio{i, p}:
      Wr.put_nat(i, Wr.put_nat(p, rest))

def core_infer_spell_tools.items(ts: List<&2, If.ToolPrio>, rest: String) -> String:
  match ts:
    case Nil{}:
      rest
    case t <> u:
      core_infer_spell_tool(t, core_infer_spell_tools.items(u, rest))

def core_infer_spell_tools(+ts: List<&2, If.ToolPrio>, rest: String) -> String:
  Wr.put_nat(List.length(&2, If.ToolPrio, ts), core_infer_spell_tools.items(ts, rest))

def core_infer_spell_req(q: FIn.Req, rest: String) -> String:
  match q:
    case FIn.Req{cap, ts, need}:
      core_infer_spell_mnat(cap, core_infer_spell_tools(ts, LawsBase.wire_spell_nats(need, rest)))

def core_infer_spell_plan(p: If.Plan, rest: String) -> String:
  match p:
    case If.Fits{ls}:
      Wr.put_nat(0n, LawsBase.wire_spell_nats(ls, rest))
    case If.Over{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))

def core_infer_spell_answer(q: FIn.Req) -> String:
  match q:
    case FIn.Req{cap, +ts, +need}:
      core_infer_spell_plan(If.plan(cap, ts, need), "")

law core_infer_answers_spelled:
  for +q: FIn.Req
  for fits: {core_infer_fits(q) == True{} : Bool}
  {FIn.ffi(core_infer_spell_req(q, "")) == core_infer_spell_answer(q) : String}

law core_infer_left_over_spelled:
  for +q: FIn.Req
  for fits: {core_infer_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FIn.ffi(core_infer_spell_req(q, SCon{c, t})) == Wr.err("strict plan request: input left over") : String}

law core_infer_unknown_cap:
  for +n: Nat
  for +rest: String
  {FIn.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("strict plan request: malformed") : String}

law core_infer_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FIn.ffi(s)) == False{} : Bool}
  exs q: FIn.Req
  {(s, (core_infer_fits(q), FIn.ffi(s))) == (core_infer_spell_req(q, ""), (True{}, core_infer_spell_answer(q))) : String & (Bool & String)}

law core_infer_malformed_unless_request:
  for +s: String
  for other: {String.eq(FIn.ffi(s), Wr.err("strict plan request: malformed")) == False{} : Bool}
  exs q: FIn.Req
  exs rest: String
  {(s, core_infer_fits(q)) == (core_infer_spell_req(q, rest), True{}) : String & Bool}

law core_infer_tags_example:
  {[FIn.ffi("1,1,2,7,3,9,0,1,9,"), FIn.ffi("1,1,2,7,3,9,0,1,7,"), FIn.ffi("0,2,7,3,9,0,0,"), FIn.ffi("1,0,2,7,3,9,0,0,")] == ["1,9,", "0,1,9,", "0,0,", "0,2,7,9,"] : List<&2, String>} & {[FIn.ffi("2,0,0,"), FIn.ffi("0,1,7,"), FIn.ffi("0,0,1,"), FIn.ffi("0,0,0,x")] == [Wr.err("strict plan request: malformed"), Wr.err("strict plan request: malformed"), Wr.err("strict plan request: malformed"), Wr.err("strict plan request: input left over")] : List<&2, String>}

def ir.mnat.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Some{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def ir.mnat.tag(t: Nat, s: String) -> Wr.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      Wr.Got{None{}, s}
    case 1n:
      ir.mnat.some(Wr.get_nat(s))
    case 2n+p:
      Wr.Bad{}

def ir.mnat(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      ir.mnat.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def ir.tool.p(i: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<If.ToolPrio>:
  match r:
    case Wr.Got{p, s}:
      Wr.Got{If.ToolPrio{i, p}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def ir.tool.i(r: Wr.Dec<Nat>) -> Wr.Dec<If.ToolPrio>:
  match r:
    case Wr.Got{i, s}:
      ir.tool.p(i, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def ir.tool(s: String) -> Wr.Dec<If.ToolPrio>:
  ir.tool.i(Wr.get_nat(s))

def ir.req.need(cap: Maybe<&2, Nat>, ts: List<&2, If.ToolPrio>, r: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<FIn.Req>:
  match r:
    case Wr.Got{need, s}:
      Wr.Got{FIn.Req{cap, ts, need}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def ir.req.ts(cap: Maybe<&2, Nat>, r: Wr.Dec<List<&2, If.ToolPrio>>) -> Wr.Dec<FIn.Req>:
  match r:
    case Wr.Got{ts, s}:
      ir.req.need(cap, ts, Wr.get_list(~Nat, ~Wr.get_nat, s))
    case Wr.Bad{}:
      Wr.Bad{}

def ir.req.cap(r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<FIn.Req>:
  match r:
    case Wr.Got{cap, s}:
      ir.req.ts(cap, Wr.get_list(~If.ToolPrio, ~ir.tool, s))
    case Wr.Bad{}:
      Wr.Bad{}

def ir.read(s: String) -> Wr.Dec<FIn.Req>:
  ir.req.cap(ir.mnat(Wr.get_nat(s)))

def is.if(-A: Data, b: Bool, t: A, e: A) -> A:
  match b:
    case True{}:
      t
    case False{}:
      e

def is.id(t: If.ToolPrio) -> Nat:
  match t:
    case If.ToolPrio{i, p}:
      i

def is.prio(t: If.ToolPrio) -> Nat:
  match t:
    case If.ToolPrio{i, p}:
      p

def is.ins(+x: If.ToolPrio, ys: List<&2, If.ToolPrio>) -> List<&2, If.ToolPrio>:
  match ys:
    case Nil{}:
      [x]
    case +y <> +yt:
      is.if(List<&2, If.ToolPrio>, Nat.is_le(is.prio(y), is.prio(x)), x <> y <> yt, y <> is.ins(x, yt))

def is.sort(ts: List<&2, If.ToolPrio>) -> List<&2, If.ToolPrio>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      is.ins(t, is.sort(rest))

def is.loose(cap: Maybe<&2, Nat>, ts: List<&2, If.ToolPrio>) -> List<&2, If.ToolPrio>:
  match cap:
    case None{}:
      Nil{}
    case Some{c}:
      List.drop(&2, If.ToolPrio, is.sort(ts), c)

def is.elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), is.elem(rest, x))

def is.needed(ls: List<&2, If.ToolPrio>, +need: List<&2, Nat>) -> Maybe<&2, Nat>:
  match ls:
    case Nil{}:
      None{}
    case +t <> rest:
      is.if(Maybe<&2, Nat>, is.elem(need, is.id(t)), Some{is.id(t)}, is.needed(rest, need))

def is.ids(ts: List<&2, If.ToolPrio>) -> List<&2, Nat>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      is.id(t) <> is.ids(rest)

def is.plan.of(m: Maybe<&2, Nat>, loose: List<&2, If.ToolPrio>) -> If.Plan:
  match m:
    case Some{i}:
      If.Over{i}
    case None{}:
      If.Fits{is.ids(loose)}

def is.plan(cap: Maybe<&2, Nat>, ts: List<&2, If.ToolPrio>, +need: List<&2, Nat>) -> If.Plan:
  +loose = is.loose(cap, ts)
  is.plan.of(is.needed(loose, need), loose)

def is.put_plan(p: If.Plan) -> String:
  match p:
    case If.Fits{ls}:
      Wr.put_nat(0n, Wr.put_list(~Nat, ~Wr.put_nat, ls, ""))
    case If.Over{i}:
      Wr.put_nat(1n, Wr.put_nat(i, ""))

def is.end(whole: Bool, q: FIn.Req) -> String:
  match whole:
    case True{}:
      match q:
        case FIn.Req{cap, ts, need}:
          is.put_plan(is.plan(cap, ts, need))
    case False{}:
      Wr.err("strict plan request: input left over")

def is.run(r: Wr.Dec<FIn.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      is.end(Wr.end(s), q)
    case Wr.Bad{}:
      Wr.err("strict plan request: malformed")

def is.spec(s: String) -> String:
  is.run(ir.read(s))

law core_infer_ffi_exact:
  for +s: String
  {FIn.ffi(s) == is.spec(s) : String}

law facts_rulebook_decides:
  for +known: List<&2, Nat>
  for +pre: List<&2, If.Rule>
  for +r: If.Rule
  for +post: List<&2, If.Rule>
  for +q: If.Query
  for dflt: Bool
  for ok: {If.compiles(known, List.append(&2, If.Rule, pre, r <> post)) == True{} : Bool}
  for hit: {If.applies(q, r) == True{} : Bool}
  for top: {If.any_at(List.append(&2, If.Rule, pre, r <> post), q, If.Rule.dir(r), 1n+If.Rule.rank(r)) == False{} : Bool}
  {Fx.decide(List.append(&2, If.Rule, pre, r <> post), q, If.Rule.dir(r), dflt) == Nat.is_eq(If.Rule.val(r), 1n) : Bool}

law facts_rulebook_default:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for dflt: Bool
  for none: {If.any_at(rs, q, d, 0n) == False{} : Bool}
  {Fx.decide(rs, q, d, dflt) == dflt : Bool}

law strict_no_cap:
  for +ts: List<&2, If.ToolPrio>
  {If.strict.of(None{}, ts) == (ts, []) : List<&2, If.ToolPrio> & List<&2, If.ToolPrio>}

law quirk_known_when_some_orig:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for some: {If.any_at(rs, q, d, 0n) == True{} : Bool}
  {If.is_known(If.lookup(rs, q, d)) == True{} : Bool}
