import Base
import ../bend/rlm_query.bend as Rq
import ../bend/ffi_rlm_query.bend as FRq
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/rlm/query.bend as QSpec

def rq_admitted(p: Rq.Plan) -> Bool:
  match p:
    case Rq.Waves{ws}:
      True{}
    case Rq.Refused{f}:
      False{}

def rq_capped(+r: Nat, +c: Nat, ws: List<&2, Nat>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(Bool.and(Nat.is_lt(0n, x), Nat.is_le(Nat.add(r, x), c)), rq_capped(r, c, t))

def rq_narrow(+w: Nat, ws: List<&2, Nat>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case Con{x, t}:
      Bool.and(Nat.is_le(x, w), rq_narrow(w, t))

def rq_text(f: Rq.Refusal) -> String:
  match f:
    case Rq.OverBudget{t, l, b}:
      String.append("rlm.query needs ", String.append(Nat.show(t), String.append(" bytes of input; the session's query budget has ", String.append(Nat.show(l), String.append(" of ", String.append(Nat.show(b), " bytes left (rlm.queryBudgetBytes)"))))))
    case Rq.Full{c}:
      String.append("rlm.query concurrency limit ", String.append(Nat.show(c), " is already full"))

def rq_shift(+n: Nat, x: Rq.Trim) -> Rq.Trim:
  match x:
    case Rq.Fits{}:
      Rq.Fits{}
    case Rq.CutAt{k}:
      Rq.CutAt{Nat.add(n, k)}

def rq_cut_then(x: Rq.Trim, +m: Nat, +a: String, b: String) -> Rq.Trim:
  match x:
    case Rq.Fits{}:
      rq_shift(QSpec.utf8(a), Rq.cut(Nat.sub(m, QSpec.utf8(a)), b))
    case Rq.CutAt{k}:
      Rq.CutAt{k}

def rq_w_req(q: FRq.Req, rest: String) -> String:
  match q:
    case FRq.QPlan{r, c, w, b, u, +ss}:
      Wr.put_nat(0n, Wr.put_nat(r, Wr.put_nat(c, Wr.put_nat(w, Wr.put_nat(b, Wr.put_nat(u, LawsBase.wire_spell_nats(ss, rest)))))))
    case FRq.QCut{m, t}:
      Wr.put_nat(1n, Wr.put_nat(m, Wr.put_str(t, rest)))

def rq_w_plan(p: Rq.Plan) -> String:
  match p:
    case Rq.Waves{+ws}:
      Wr.put_nat(0n, LawsBase.wire_spell_nats(ws, ""))
    case Rq.Refused{f}:
      Wr.put_nat(1n, Wr.put_str(rq_text(f), ""))

def rq_w_trim(x: Rq.Trim) -> String:
  match x:
    case Rq.Fits{}:
      Wr.put_nat(0n, "")
    case Rq.CutAt{k}:
      Wr.put_nat(1n, Wr.put_nat(k, ""))

def rq_w_reply(q: FRq.Req) -> String:
  match q:
    case FRq.QPlan{+r, +c, +w, +b, +u, +ss}:
      rq_w_plan(QSpec.plan(r, c, w, b, u, ss))
    case FRq.QCut{+m, +t}:
      rq_w_trim(QSpec.cut(m, t))

def rq_fit_req(q: FRq.Req) -> Bool:
  match q:
    case FRq.QPlan{r, c, w, b, u, +ss}:
      Bool.and(LawsBase.wire_fits(r), Bool.and(LawsBase.wire_fits(c), Bool.and(LawsBase.wire_fits(w), Bool.and(LawsBase.wire_fits(b), Bool.and(LawsBase.wire_fits(u), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ss)), LawsBase.wire_nats_fit(ss)))))))
    case FRq.QCut{m, +t}:
      Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(String.length(t)))

law rlm_query_plan_spec:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  {Rq.plan(r, c, w, b, u, sizes) == QSpec.plan(r, c, w, b, u, sizes) : Rq.Plan}

law rlm_query_budget_refuses:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for set: {Nat.is_lt(0n, b) == True{} : Bool}
  for over: {Nat.is_lt(b, Nat.add(u, QSpec.total(sizes))) == True{} : Bool}
  {Rq.plan(r, c, w, b, u, sizes) == Rq.Refused{Rq.OverBudget{QSpec.total(sizes), Nat.sub(b, u), b}} : Rq.Plan}

law rlm_query_full_refuses:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for within: {Bool.or(Nat.is_eq(b, 0n), Nat.is_le(Nat.add(u, QSpec.total(sizes)), b)) == True{} : Bool}
  for full: {Nat.is_le(c, r) == True{} : Bool}
  {Rq.plan(r, c, w, b, u, sizes) == Rq.Refused{Rq.Full{c}} : Rq.Plan}

law rlm_query_admits:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for within: {Bool.or(Nat.is_eq(b, 0n), Nat.is_le(Nat.add(u, QSpec.total(sizes)), b)) == True{} : Bool}
  for room: {Nat.is_lt(r, c) == True{} : Bool}
  {rq_admitted(Rq.plan(r, c, w, b, u, sizes)) == True{} : Bool}

law rlm_query_cap_bound:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for +ws: List<&2, Nat>
  for e: {Rq.plan(r, c, w, b, u, sizes) == Rq.Waves{ws} : Rq.Plan}
  {rq_capped(r, c, ws) == True{} : Bool}

law rlm_query_width_bound:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for +ws: List<&2, Nat>
  for set: {Nat.is_lt(0n, w) == True{} : Bool}
  for e: {Rq.plan(r, c, w, b, u, sizes) == Rq.Waves{ws} : Rq.Plan}
  {rq_narrow(w, ws) == True{} : Bool}

law rlm_query_covers:
  for +r: Nat
  for +c: Nat
  for +w: Nat
  for +b: Nat
  for +u: Nat
  for +sizes: List<&2, Nat>
  for +ws: List<&2, Nat>
  for e: {Rq.plan(r, c, w, b, u, sizes) == Rq.Waves{ws} : Rq.Plan}
  {QSpec.total(ws) == List.length(&2, Nat, sizes) : Nat}

law rlm_query_plan_example:
  {[Rq.plan(0n, 4n, 0n, 0n, 0n, [1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n]), Rq.plan(0n, 4n, 3n, 0n, 0n, [1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n, 1n]), Rq.plan(3n, 4n, 0n, 0n, 0n, [1n, 1n, 1n]), Rq.plan(0n, 4n, 0n, 10n, 4n, [5n, 5n]), Rq.plan(0n, 4n, 0n, 10n, 4n, [3n, 3n]), Rq.plan(4n, 4n, 0n, 0n, 0n, [1n]), Rq.plan(0n, 4n, 0n, 0n, 0n, [])] == [Rq.Waves{[4n, 4n, 2n]}, Rq.Waves{[3n, 3n, 3n, 1n]}, Rq.Waves{[1n, 1n, 1n]}, Rq.Refused{Rq.OverBudget{10n, 6n, 10n}}, Rq.Waves{[2n]}, Rq.Refused{Rq.Full{4n}}, Rq.Waves{[]}] : List<&2, Rq.Plan>}

law rlm_query_text_example:
  {[Rq.text(Rq.OverBudget{10n, 6n, 10n}), Rq.text(Rq.Full{4n})] == ["rlm.query needs 10 bytes of input; the session's query budget has 6 of 10 bytes left (rlm.queryBudgetBytes)", "rlm.query concurrency limit 4 is already full"] : List<&2, String>}

law rlm_query_cut_spec:
  for +m: Nat
  for +t: String
  {Rq.cut(m, t) == QSpec.cut(m, t) : Rq.Trim}

law rlm_query_cut_within:
  for +m: Nat
  for +t: String
  for +k: Nat
  for e: {Rq.cut(m, t) == Rq.CutAt{k} : Rq.Trim}
  {Nat.is_le(k, m) == True{} : Bool}

law rlm_query_cut_append:
  for +m: Nat
  for +a: String
  for +b: String
  {Rq.cut(m, String.append(a, b)) == rq_cut_then(Rq.cut(m, a), m, a, b) : Rq.Trim}

law rlm_query_cut_example:
  {[Rq.cut(2n, "héllo"), Rq.cut(2n, "ab"), Rq.cut(3n, "a😀"), Rq.cut(0n, "a"), Rq.cut(1n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}}), Rq.cut(4n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}}), Rq.cut(5n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}}), Rq.cut(10n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}}), Rq.cut(14n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}}), Rq.cut(15n, SCon{Chr{127}, SCon{Chr{128}, SCon{Chr{2047}, SCon{Chr{2048}, SCon{Chr{65535}, SCon{Chr{65536}, SNil{}}}}}}})] == [Rq.CutAt{1n}, Rq.Fits{}, Rq.CutAt{1n}, Rq.CutAt{0n}, Rq.CutAt{1n}, Rq.CutAt{3n}, Rq.CutAt{5n}, Rq.CutAt{8n}, Rq.CutAt{11n}, Rq.Fits{}] : List<&2, Rq.Trim>}

law rlm_query_entry_answers:
  for +q: FRq.Req
  for fit: {rq_fit_req(q) == True{} : Bool}
  {FRq.ffi(rq_w_req(q, "")) == rq_w_reply(q) : String}

law rlm_query_entry_left_over:
  for +q: FRq.Req
  for +ch: Char
  for +t: String
  for fit: {rq_fit_req(q) == True{} : Bool}
  {FRq.ffi(rq_w_req(q, SCon{ch, t})) == Wr.err("rlm_query: malformed request") : String}

law rlm_query_entry_reads:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRq.ffi(s)) == False{} : Bool}
  exs q: FRq.Req
  {s == rq_w_req(q, "") : String} & {rq_fit_req(q) == True{} : Bool}

law rlm_query_entry_malformed_exact:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FRq.ffi(s)) == True{} : Bool}
  {FRq.ffi(s) == Wr.err("rlm_query: malformed request") : String}

law rlm_query_entry_example:
  {[FRq.ffi("0,0,4,0,0,0,3,1,1,1,"), FRq.ffi("0,4,4,0,0,0,1,1,"), FRq.ffi("1,2,5,héllo"), FRq.ffi("1,2,2,ab"), FRq.ffi("1,2,5,héllo!"), FRq.ffi("2,"), FRq.ffi("0,0,4,0,0,0,2,1,")] == ["0,1,3,", "1,45,rlm.query concurrency limit 4 is already full", "1,1,", "0,", Wr.err("rlm_query: malformed request"), Wr.err("rlm_query: malformed request"), Wr.err("rlm_query: malformed request")] : List<&2, String>}
