import Base
import ../../bend/effort.bend as Ef
import ../../bend/ffi_effort.bend as FEf
import ../../bend/infer.bend as If
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

law quirk_ladder_offered_exact:
  for +explicit: Maybe<&2, Ef.LvMap>
  for +rule: Maybe<&2, Ef.LvMap>
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(Ef.offered(If.lad.model(True{}, explicit, rule, d)), l) == If.lad.keep(l, Ef.entry(l, If.lad.chosen(explicit, rule)), If.Defaults.reasoning(d)) : Bool}

law quirk_ladder_plain_exact:
  for +explicit: Maybe<&2, Ef.LvMap>
  for +rule: Maybe<&2, Ef.LvMap>
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(Ef.offered(If.lad.model(False{}, explicit, rule, d)), l) == Ef.has(If.Defaults.plain(d), l) : Bool}

def core_lvs_fit(ls: List<&2, Ef.Lv>) -> Bool:
  LawsBase.wire_fits(List.length(&2, Ef.Lv, ls))

def core_facts_fit(f: FEf.Facts) -> Bool:
  match f:
    case FEf.Facts{flag, by_map, explicit, rule, reasoning, plain}:
      Bool.and(core_lvs_fit(reasoning), core_lvs_fit(plain))

def core_effort_fits(q: FEf.Req) -> Bool:
  match q:
    case FEf.Offered{f}:
      core_facts_fit(f)
    case FEf.Clamp{f, l}:
      core_facts_fit(f)
    case FEf.Cycle{f, l, d}:
      core_facts_fit(f)

def core_effort_model(f: FEf.Facts) -> Ef.Mdl:
  match f:
    case FEf.Facts{flag, by_map, +explicit, rule, reasoning, plain}:
      If.lad.model(If.lad.reasons(flag, by_map, explicit), explicit, rule, If.Defaults{reasoning, plain})

law core_effort_round_trip:
  for +q: FEf.Req
  for rest: String
  for h: {core_effort_fits(q) == True{} : Bool}
  {FEf.get_req(FEf.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FEf.Req>}

law core_effort_offered:
  for +f: FEf.Facts
  for h: {core_effort_fits(FEf.Offered{f}) == True{} : Bool}
  {FEf.ffi(FEf.put_req(FEf.Offered{f}, "")) == Wr.put_list(~Ef.Lv, ~FEf.put_lv, Ef.offered(core_effort_model(f)), "") : String}

law core_effort_clamp:
  for +f: FEf.Facts
  for +l: Ef.Lv
  for h: {core_effort_fits(FEf.Clamp{f, l}) == True{} : Bool}
  {FEf.ffi(FEf.put_req(FEf.Clamp{f, l}, "")) == FEf.put_lv(Ef.clamp(core_effort_model(f), l), "") : String}

law core_effort_cycle:
  for +f: FEf.Facts
  for +l: Ef.Lv
  for +d: Ef.Dir
  for h: {core_effort_fits(FEf.Cycle{f, l, d}) == True{} : Bool}
  {FEf.ffi(FEf.put_req(FEf.Cycle{f, l, d}, "")) == FEf.put_mlv(Ef.cycle(core_effort_model(f), l, d), "") : String}

law core_effort_left_over:
  for +q: FEf.Req
  for c: Char
  for rest: String
  for h: {core_effort_fits(q) == True{} : Bool}
  {FEf.ffi(FEf.put_req(q, SCon{c, rest})) == Wr.err("ladder request: input left over") : String}

law core_effort_req_example:
  {core_effort_fits(FEf.Cycle{FEf.Facts{True{}, False{}, None{}, Some{Ef.LvMap{Ef.Missing{}, Ef.Null{}, Ef.Wire{}, Ef.Wire{}, Ef.Wire{}, Ef.Null{}, Ef.Missing{}}}, [Ef.Low{}, Ef.High{}], Nil{}}, Ef.Medium{}, Ef.Backward{}}) == True{} : Bool} & {FEf.put_req(FEf.Cycle{FEf.Facts{True{}, False{}, None{}, Some{Ef.LvMap{Ef.Missing{}, Ef.Null{}, Ef.Wire{}, Ef.Wire{}, Ef.Wire{}, Ef.Null{}, Ef.Missing{}}}, [Ef.Low{}, Ef.High{}], Nil{}}, Ef.Medium{}, Ef.Backward{}}, "") == "2,TF0,1,0,1,2,2,2,1,0,2,2,4,0,3,1," : String}

law core_effort_reply_example:
  {FEf.put_lv(Ef.Off{}, FEf.put_lv(Ef.Minimal{}, FEf.put_lv(Ef.Low{}, FEf.put_lv(Ef.Medium{}, FEf.put_lv(Ef.High{}, FEf.put_lv(Ef.Xhigh{}, FEf.put_lv(Ef.Max{}, ""))))))) == "0,1,2,3,4,5,6," : String} & {FEf.put_mlv(None{}, FEf.put_mlv(Some{Ef.High{}}, "")) == "0,1,4," : String}

law core_effort_malformed_example:
  {FEf.get_req("3,") == Wr.Bad{} : Wr.Dec<FEf.Req>} & {FEf.ffi("3,") == Wr.err("ladder request: malformed") : String}

def core_effort_spell_lv(l: Ef.Lv, rest: String) -> String:
  match l:
    case Ef.Off{}:
      Wr.put_nat(0n, rest)
    case Ef.Minimal{}:
      Wr.put_nat(1n, rest)
    case Ef.Low{}:
      Wr.put_nat(2n, rest)
    case Ef.Medium{}:
      Wr.put_nat(3n, rest)
    case Ef.High{}:
      Wr.put_nat(4n, rest)
    case Ef.Xhigh{}:
      Wr.put_nat(5n, rest)
    case Ef.Max{}:
      Wr.put_nat(6n, rest)

def core_effort_spell_ent(e: Ef.Ent, rest: String) -> String:
  match e:
    case Ef.Missing{}:
      Wr.put_nat(0n, rest)
    case Ef.Null{}:
      Wr.put_nat(1n, rest)
    case Ef.Wire{}:
      Wr.put_nat(2n, rest)

def core_effort_spell_map(m: Ef.LvMap, rest: String) -> String:
  match m:
    case Ef.LvMap{o, mi, lo, me, hi, xh, mx}:
      core_effort_spell_ent(o, core_effort_spell_ent(mi, core_effort_spell_ent(lo, core_effort_spell_ent(me, core_effort_spell_ent(hi, core_effort_spell_ent(xh, core_effort_spell_ent(mx, rest)))))))

def core_effort_spell_mmap(m: Maybe<&2, Ef.LvMap>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, core_effort_spell_map(x, rest))

def core_effort_spell_dir(d: Ef.Dir, rest: String) -> String:
  match d:
    case Ef.Forward{}:
      Wr.put_nat(0n, rest)
    case Ef.Backward{}:
      Wr.put_nat(1n, rest)

def core_effort_spell_lvs.items(ls: List<&2, Ef.Lv>, rest: String) -> String:
  match ls:
    case Nil{}:
      rest
    case l <> t:
      core_effort_spell_lv(l, core_effort_spell_lvs.items(t, rest))

def core_effort_spell_lvs(+ls: List<&2, Ef.Lv>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Ef.Lv, ls), core_effort_spell_lvs.items(ls, rest))

def core_effort_spell_facts(f: FEf.Facts, rest: String) -> String:
  match f:
    case FEf.Facts{flag, by_map, explicit, rule, reasoning, plain}:
      Wr.put_bool(flag, Wr.put_bool(by_map, core_effort_spell_mmap(explicit, core_effort_spell_mmap(rule, core_effort_spell_lvs(reasoning, core_effort_spell_lvs(plain, rest))))))

def core_effort_spell_req(q: FEf.Req, rest: String) -> String:
  match q:
    case FEf.Offered{f}:
      Wr.put_nat(0n, core_effort_spell_facts(f, rest))
    case FEf.Clamp{f, l}:
      Wr.put_nat(1n, core_effort_spell_facts(f, core_effort_spell_lv(l, rest)))
    case FEf.Cycle{f, l, d}:
      Wr.put_nat(2n, core_effort_spell_facts(f, core_effort_spell_lv(l, core_effort_spell_dir(d, rest))))

def core_effort_spell_mlv(m: Maybe<&2, Ef.Lv>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{l}:
      Wr.put_nat(1n, core_effort_spell_lv(l, rest))

def core_effort_spell_answer(q: FEf.Req) -> String:
  match q:
    case FEf.Offered{f}:
      core_effort_spell_lvs(Ef.offered(core_effort_model(f)), "")
    case FEf.Clamp{f, l}:
      core_effort_spell_lv(Ef.clamp(core_effort_model(f), l), "")
    case FEf.Cycle{f, l, d}:
      core_effort_spell_mlv(Ef.cycle(core_effort_model(f), l, d), "")

law core_effort_answers_spelled:
  for +q: FEf.Req
  for fits: {core_effort_fits(q) == True{} : Bool}
  {FEf.ffi(core_effort_spell_req(q, "")) == core_effort_spell_answer(q) : String}

law core_effort_left_over_spelled:
  for +q: FEf.Req
  for fits: {core_effort_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FEf.ffi(core_effort_spell_req(q, SCon{c, t})) == Wr.err("ladder request: input left over") : String}

law core_effort_unknown_request:
  for +n: Nat
  for +rest: String
  {FEf.ffi(Wr.put_nat(3n+n, rest)) == Wr.err("ladder request: malformed") : String}

law core_effort_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FEf.ffi(s)) == False{} : Bool}
  exs q: FEf.Req
  {(s, (core_effort_fits(q), FEf.ffi(s))) == (core_effort_spell_req(q, ""), (True{}, core_effort_spell_answer(q))) : String & (Bool & String)}

law core_effort_malformed_unless_request:
  for +s: String
  for other: {String.eq(FEf.ffi(s), Wr.err("ladder request: malformed")) == False{} : Bool}
  exs q: FEf.Req
  exs rest: String
  {(s, core_effort_fits(q)) == (core_effort_spell_req(q, rest), True{}) : String & Bool}

law core_effort_tags_example:
  {[FEf.ffi("0,TF0,1,0,1,2,2,2,1,0,2,2,4,0,"), FEf.ffi("1,TF0,1,0,1,2,2,2,1,0,2,2,4,0,0,"), FEf.ffi("2,TF0,1,0,1,2,2,2,1,0,2,2,4,0,4,0,"), FEf.ffi("2,TF0,1,0,1,2,2,2,1,0,2,2,4,0,3,1,"), FEf.ffi("0,FF0,0,0,0,"), FEf.ffi("2,FF0,0,0,0,4,0,")] == ["3,2,3,4,", "2,", "1,2,", "1,2,", "0,", "0,"] : List<&2, String>} & {[FEf.ffi("3,FF0,0,0,0,"), FEf.ffi("1,FF0,0,0,0,7,"), FEf.ffi("2,FF0,0,0,0,4,2,"), FEf.ffi("0,FF1,3,0,0,0,0,0,0,0,0,0,"), FEf.ffi("0,FF2,0,0,0,"), FEf.ffi("0,XF0,0,0,0,"), FEf.ffi("0,FF0,0,0,0,x")] == [Wr.err("ladder request: malformed"), Wr.err("ladder request: malformed"), Wr.err("ladder request: malformed"), Wr.err("ladder request: malformed"), Wr.err("ladder request: malformed"), Wr.err("ladder request: malformed"), Wr.err("ladder request: input left over")] : List<&2, String>}

law quirk_ladder_model_offers:
  for r: Bool
  for +explicit: Maybe<&2, Ef.LvMap>
  for +rule: Maybe<&2, Ef.LvMap>
  for +d: If.Defaults
  {Ef.offered(If.lad.model(r, explicit, rule, d)) == If.lad.offered(r, explicit, rule, d) : List<&2, Ef.Lv>}

law quirk_ladder_plain_exact_orig:
  for +explicit: Maybe<&2, Ef.LvMap>
  for +rule: Maybe<&2, Ef.LvMap>
  for +d: If.Defaults
  for +l: Ef.Lv
  {Ef.has(If.lad.offered(False{}, explicit, rule, d), l) == Ef.has(If.Defaults.plain(d), l) : Bool}
