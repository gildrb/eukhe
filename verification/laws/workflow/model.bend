import Base
import ../../bend/ffi_workflow.bend as FW
import ../../bend/wire.bend as Wr
import ../../bend/workflow.bend as W
import ../../bend/workflow_admission.bend as A
import ../base.bend as LawsBase

def wf_answered(s: W.Sts) -> Bool:
  match s:
    case W.Queued{}:
      False{}
    case W.Running{}:
      False{}
    case W.Finished{}:
      True{}
    case W.Erred{}:
      False{}
    case W.Cancelled{}:
      False{}
    case W.Cached{}:
      True{}

def wf_failed(s: W.Sts) -> Bool:
  match s:
    case W.Queued{}:
      False{}
    case W.Running{}:
      False{}
    case W.Finished{}:
      False{}
    case W.Erred{}:
      True{}
    case W.Cancelled{}:
      True{}
    case W.Cached{}:
      False{}

def wf_ended(+s: W.Sts) -> Bool:
  Bool.or(wf_answered(s), wf_failed(s))

def wf_has(rs: List<&2, W.Row>, +k: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case W.Row{key, s} <> rest:
      Bool.or(Bool.and(Nat.is_eq(key, k), wf_answered(s)), wf_has(rest, k))

def wf_conc_ok(+v: Nat, c: Nat, cap: Nat) -> Bool:
  match cap:
    case 0n:
      Nat.is_eq(v, c)
    case 1n++x:
      Bool.and(Nat.is_le(v, 1n+x), Bool.or(Nat.is_eq(v, c), Nat.is_eq(v, 1n+x)))

def wf_limits_ok(l: W.Limits, +c: Nat, m: Nat, cap: Nat) -> Bool:
  match l:
    case W.Limits{+v, n}:
      Bool.and(Nat.is_eq(n, m), Bool.and(Nat.is_le(v, c), wf_conc_ok(v, c, cap)))

law wf_ended_ordinal_replays:
  for +s: W.Sts
  for k: Nat
  for rs: List<&2, W.Row>
  for p: W.Pool
  for ended: {wf_ended(s) == True{} : Bool}
  {W.admit(Some{s}, k, rs, p) == (W.Ended{}, p) : W.Admit & W.Pool}

law wf_live_ordinal_reattaches:
  for +s: W.Sts
  for k: Nat
  for rs: List<&2, W.Row>
  for p: W.Pool
  for live: {wf_ended(s) == False{} : Bool}
  {W.admit(Some{s}, k, rs, p) == (W.Reattach{}, p) : W.Admit & W.Pool}

law wf_reuses_first_answered:
  for +k: Nat
  for +pre: List<&2, W.Row>
  for +s: W.Sts
  for post: List<&2, W.Row>
  for p: W.Pool
  for first: {wf_has(pre, k) == False{} : Bool}
  for answered: {wf_answered(s) == True{} : Bool}
  {W.admit(None{}, k, List.append(&2, W.Row, pre, W.Row{k, s} <> post), p) == (W.Reuse{List.length(&2, W.Row, pre)}, p) : W.Admit & W.Pool}

law wf_spawns_within_budget:
  for +k: Nat
  for +rs: List<&2, W.Row>
  for t: Nat
  for l: Nat
  for miss: {wf_has(rs, k) == False{} : Bool}
  {W.admit(None{}, k, rs, W.Pool{t, 1n+l}) == (W.Spawn{}, W.Pool{1n+t, l}) : W.Admit & W.Pool}

law wf_refused_when_spent:
  for +k: Nat
  for +rs: List<&2, W.Row>
  for t: Nat
  for miss: {wf_has(rs, k) == False{} : Bool}
  {W.admit(None{}, k, rs, W.Pool{t, 0n}) == (W.Refused{}, W.Pool{t, 0n}) : W.Admit & W.Pool}

law wf_admit_example:
  {W.admit(None{}, 0n, [], W.Pool{0n, 2n}) == (W.Spawn{}, W.Pool{1n, 1n}) : W.Admit & W.Pool} & {W.admit(None{}, 0n, [], W.Pool{1n, 1n}) == (W.Spawn{}, W.Pool{2n, 0n}) : W.Admit & W.Pool} & {W.admit(None{}, 0n, [], W.Pool{2n, 0n}) == (W.Refused{}, W.Pool{2n, 0n}) : W.Admit & W.Pool} & {W.admit(Some{W.Queued{}}, 0n, [], W.Pool{2n, 0n}) == (W.Reattach{}, W.Pool{2n, 0n}) : W.Admit & W.Pool} & {W.admit(None{}, 0n, [W.Row{0n, W.Finished{}}, W.Row{1n, W.Erred{}}], W.Pool{0n, 1n}) == (W.Reuse{0n}, W.Pool{0n, 1n}) : W.Admit & W.Pool} & {W.admit(None{}, 0n, [W.Row{1n, W.Finished{}}, W.Row{0n, W.Erred{}}], W.Pool{0n, 1n}) == (W.Spawn{}, W.Pool{1n, 0n}) : W.Admit & W.Pool}

law wf_limits_effective:
  for +c: Nat
  for +m: Nat
  for +cap: Nat
  {wf_limits_ok(W.effective(W.Limits{c, m}, cap), c, m, cap) == True{} : Bool}

def wfw_row_fits(r: W.Row) -> Bool:
  match r:
    case W.Row{k, s}:
      LawsBase.wire_fits(k)

def wfw_rows_fit(rs: List<&2, W.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case Con{r, t}:
      Bool.and(wfw_row_fits(r), wfw_rows_fit(t))

def wfw_pool_fits(p: W.Pool) -> Bool:
  match p:
    case W.Pool{t, l}:
      Bool.and(LawsBase.wire_fits(t), LawsBase.wire_fits(l))

def wfw_req_fits(r: FW.Req) -> Bool:
  match r:
    case FW.AdmitReq{prior, k, +rows, p}:
      Bool.and(LawsBase.wire_fits(k), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, W.Row, rows)), wfw_rows_fit(rows)), wfw_pool_fits(p)))
    case FW.LimitsReq{c, m, cap}:
      Bool.and(LawsBase.wire_fits(c), Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(cap)))

def wfw_admit_fits(a: W.Admit) -> Bool:
  match a:
    case W.Ended{}:
      True{}
    case W.Reattach{}:
      True{}
    case W.Reuse{i}:
      LawsBase.wire_fits(i)
    case W.Spawn{}:
      True{}
    case W.Refused{}:
      True{}

def wfw_limits_fits(l: W.Limits) -> Bool:
  match l:
    case W.Limits{c, m}:
      Bool.and(LawsBase.wire_fits(c), LawsBase.wire_fits(m))

law wfw_sts_round_trip:
  for s: W.Sts
  for rest: String
  {FW.get_sts(FW.put_sts(s, rest)) == Wr.Got{s, rest} : Wr.Dec<W.Sts>}

law wfw_prior_round_trip:
  for m: Maybe<&2, W.Sts>
  for rest: String
  {FW.get_prior(FW.put_prior(m, rest)) == Wr.Got{m, rest} : Wr.Dec<Maybe<&2, W.Sts>>}

law wfw_row_round_trip:
  for +r: W.Row
  for rest: String
  for h: {wfw_row_fits(r) == True{} : Bool}
  {FW.get_row(FW.put_row(r, rest)) == Wr.Got{r, rest} : Wr.Dec<W.Row>}

law wfw_rows_round_trip:
  for +rs: List<&2, W.Row>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, W.Row, rs)), wfw_rows_fit(rs)) == True{} : Bool}
  {Wr.get_list(~W.Row, ~FW.get_row, Wr.put_list(~W.Row, ~FW.put_row, rs, rest)) == Wr.Got{rs, rest} : Wr.Dec<List<&2, W.Row>>}

law wfw_pool_round_trip:
  for +p: W.Pool
  for rest: String
  for h: {wfw_pool_fits(p) == True{} : Bool}
  {FW.get_pool(FW.put_pool(p, rest)) == Wr.Got{p, rest} : Wr.Dec<W.Pool>}

law wfw_req_round_trip:
  for +r: FW.Req
  for rest: String
  for h: {wfw_req_fits(r) == True{} : Bool}
  {FW.get_req(FW.put_req(r, rest)) == Wr.Got{r, rest} : Wr.Dec<FW.Req>}

law wfw_admit_round_trip:
  for +a: W.Admit
  for rest: String
  for h: {wfw_admit_fits(a) == True{} : Bool}
  {FW.get_admit(FW.put_admit(a, rest)) == Wr.Got{a, rest} : Wr.Dec<W.Admit>}

law wfw_decision_round_trip:
  for +a: W.Admit
  for +p: W.Pool
  for rest: String
  for h: {Bool.and(wfw_admit_fits(a), wfw_pool_fits(p)) == True{} : Bool}
  {FW.get_decision(FW.put_decision((a, p), rest)) == Wr.Got{(a, p), rest} : Wr.Dec<+Sigma<W.Admit, x => W.Pool>>}

law wfw_limits_round_trip:
  for +l: W.Limits
  for rest: String
  for h: {wfw_limits_fits(l) == True{} : Bool}
  {FW.get_limits(FW.put_limits(l, rest)) == Wr.Got{l, rest} : Wr.Dec<W.Limits>}

law wfw_left_over:
  for +r: FW.Req
  for c: Char
  for rest: String
  for h: {wfw_req_fits(r) == True{} : Bool}
  {FW.ffi(FW.put_req(r, SCon{c, rest})) == Wr.err("workflow: input left over") : String}

law wfw_tags_example:
  {FW.put_sts(W.Queued{}, FW.put_sts(W.Running{}, FW.put_sts(W.Finished{}, FW.put_sts(W.Erred{}, FW.put_sts(W.Cancelled{}, FW.put_sts(W.Cached{}, "")))))) == "0,1,2,3,4,5," : String} & {FW.put_admit(W.Ended{}, FW.put_admit(W.Reattach{}, FW.put_admit(W.Reuse{9n}, FW.put_admit(W.Spawn{}, FW.put_admit(W.Refused{}, ""))))) == "0,1,2,9,3,4," : String}

law wfw_prior_example:
  {FW.put_prior(None{}, FW.put_prior(Some{W.Finished{}}, "")) == "0,1,2," : String}

law wfw_row_example:
  {wfw_row_fits(W.Row{3n, W.Erred{}}) == True{} : Bool} & {FW.put_row(W.Row{3n, W.Erred{}}, "") == "3,3," : String}

law wfw_rows_example:
  {Bool.and(LawsBase.wire_fits(List.length(&2, W.Row, [W.Row{3n, W.Erred{}}, W.Row{4n, W.Cached{}}])), wfw_rows_fit([W.Row{3n, W.Erred{}}, W.Row{4n, W.Cached{}}])) == True{} : Bool} & {Wr.put_list(~W.Row, ~FW.put_row, [W.Row{3n, W.Erred{}}, W.Row{4n, W.Cached{}}], "") == "2,3,3,4,5," : String}

law wfw_pool_example:
  {wfw_pool_fits(W.Pool{1n, 2n}) == True{} : Bool} & {FW.put_pool(W.Pool{1n, 2n}, "") == "1,2," : String}

law wfw_admit_req_example:
  {wfw_req_fits(FW.AdmitReq{Some{W.Cached{}}, 7n, [W.Row{3n, W.Erred{}}], W.Pool{1n, 2n}}) == True{} : Bool} & {FW.put_req(FW.AdmitReq{Some{W.Cached{}}, 7n, [W.Row{3n, W.Erred{}}], W.Pool{1n, 2n}}, "") == "0,1,5,7,1,3,3,1,2," : String}

law wfw_limits_req_example:
  {wfw_req_fits(FW.LimitsReq{4n, 9n, 2n}) == True{} : Bool} & {FW.put_req(FW.LimitsReq{4n, 9n, 2n}, "") == "1,4,9,2," : String}

law wfw_admit_example:
  {wfw_admit_fits(W.Reuse{2n}) == True{} : Bool} & {FW.put_admit(W.Reuse{2n}, "") == "2,2," : String}

law wfw_decision_example:
  {Bool.and(wfw_admit_fits(W.Reuse{2n}), wfw_pool_fits(W.Pool{1n, 0n})) == True{} : Bool} & {FW.put_decision((W.Reuse{2n}, W.Pool{1n, 0n}), "") == "2,2,1,0," : String}

law wfw_limits_example:
  {wfw_limits_fits(W.Limits{2n, 9n}) == True{} : Bool} & {FW.put_limits(W.Limits{2n, 9n}, "") == "2,9," : String}

law wfw_ffi_example:
  {FW.ffi("1,4,9,2,") == "2,9," : String}

law wfw_malformed_example:
  {FW.get_req("2,") == Wr.Bad{} : Wr.Dec<FW.Req>} & {FW.ffi("2,") == Wr.err("workflow: malformed request") : String}

def wfw_spell_sts(s: W.Sts, rest: String) -> String:
  match s:
    case W.Queued{}:
      Wr.put_nat(0n, rest)
    case W.Running{}:
      Wr.put_nat(1n, rest)
    case W.Finished{}:
      Wr.put_nat(2n, rest)
    case W.Erred{}:
      Wr.put_nat(3n, rest)
    case W.Cancelled{}:
      Wr.put_nat(4n, rest)
    case W.Cached{}:
      Wr.put_nat(5n, rest)

def wfw_spell_prior(m: Maybe<&2, W.Sts>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{s}:
      Wr.put_nat(1n, wfw_spell_sts(s, rest))

def wfw_spell_row(r: W.Row, rest: String) -> String:
  match r:
    case W.Row{k, s}:
      Wr.put_nat(k, wfw_spell_sts(s, rest))

def wfw_spell_rows.items(rs: List<&2, W.Row>, rest: String) -> String:
  match rs:
    case Nil{}:
      rest
    case Con{r, t}:
      wfw_spell_row(r, wfw_spell_rows.items(t, rest))

def wfw_spell_rows(+rs: List<&2, W.Row>, rest: String) -> String:
  Wr.put_nat(List.length(&2, W.Row, rs), wfw_spell_rows.items(rs, rest))

def wfw_spell_pool(p: W.Pool, rest: String) -> String:
  match p:
    case W.Pool{t, l}:
      Wr.put_nat(t, Wr.put_nat(l, rest))

def wfw_spell_req(q: FW.Req, rest: String) -> String:
  match q:
    case FW.AdmitReq{prior, k, rows, p}:
      Wr.put_nat(0n, wfw_spell_prior(prior, Wr.put_nat(k, wfw_spell_rows(rows, wfw_spell_pool(p, rest)))))
    case FW.LimitsReq{c, m, cap}:
      Wr.put_nat(1n, Wr.put_nat(c, Wr.put_nat(m, Wr.put_nat(cap, rest))))

def wfw_spell_admit(a: W.Admit, rest: String) -> String:
  match a:
    case W.Ended{}:
      Wr.put_nat(0n, rest)
    case W.Reattach{}:
      Wr.put_nat(1n, rest)
    case W.Reuse{i}:
      Wr.put_nat(2n, Wr.put_nat(i, rest))
    case W.Spawn{}:
      Wr.put_nat(3n, rest)
    case W.Refused{}:
      Wr.put_nat(4n, rest)

def wfw_spell_decision(d: W.Admit & W.Pool) -> String:
  (a, p) = d
  wfw_spell_admit(a, wfw_spell_pool(p, ""))

def wfw_spell_limits(l: W.Limits) -> String:
  match l:
    case W.Limits{c, m}:
      Wr.put_nat(c, Wr.put_nat(m, ""))

def wfw_spell_answer(q: FW.Req) -> String:
  match q:
    case FW.AdmitReq{prior, k, rows, p}:
      wfw_spell_decision(W.admit(prior, k, rows, p))
    case FW.LimitsReq{c, m, cap}:
      wfw_spell_limits(W.effective(W.Limits{c, m}, cap))

law wfw_answers_spelled:
  for +q: FW.Req
  for fits: {wfw_req_fits(q) == True{} : Bool}
  {FW.ffi(wfw_spell_req(q, "")) == wfw_spell_answer(q) : String}

law wfw_left_over_spelled:
  for +q: FW.Req
  for fits: {wfw_req_fits(q) == True{} : Bool}
  for +c: Char
  for +rest: String
  {FW.ffi(wfw_spell_req(q, SCon{c, rest})) == Wr.err("workflow: input left over") : String}

law wfw_unknown_kind:
  for +n: Nat
  for +rest: String
  {FW.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("workflow: malformed request") : String}

law wfw_unknown_prior:
  for +n: Nat
  for +rest: String
  {FW.ffi(Wr.put_nat(0n, Wr.put_nat(2n+n, rest))) == Wr.err("workflow: malformed request") : String}

law wfw_unknown_prior_sts:
  for +n: Nat
  for +rest: String
  {FW.ffi(Wr.put_nat(0n, Wr.put_nat(1n, Wr.put_nat(6n+n, rest)))) == Wr.err("workflow: malformed request") : String}

law wfw_unknown_row_sts:
  for +m: Maybe<&2, W.Sts>
  for +k: Nat
  for +c: Nat
  for +key: Nat
  for fits: {Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(1n+c), LawsBase.wire_fits(key))) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FW.ffi(Wr.put_nat(0n, wfw_spell_prior(m, Wr.put_nat(k, Wr.put_nat(1n+c, Wr.put_nat(key, Wr.put_nat(6n+n, rest))))))) == Wr.err("workflow: malformed request") : String}

law wfw_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FW.ffi(s)) == False{} : Bool}
  exs q: FW.Req
  {(s, (wfw_req_fits(q), FW.ffi(s))) == (wfw_spell_req(q, ""), (True{}, wfw_spell_answer(q))) : String & (Bool & String)}

law wfw_malformed_unless_request:
  for +s: String
  for other: {String.eq(FW.ffi(s), Wr.err("workflow: malformed request")) == False{} : Bool}
  exs q: FW.Req
  exs rest: String
  {(s, wfw_req_fits(q)) == (wfw_spell_req(q, rest), True{}) : String & Bool}

law wfw_ffi_tags_example:
  {[FW.ffi("0,0,7,0,0,3,"), FW.ffi("0,0,7,0,2,0,"), FW.ffi("0,0,7,2,7,3,7,5,0,3,"), FW.ffi("0,0,7,2,7,0,7,2,0,0,"), FW.ffi("0,0,7,2,7,4,7,1,0,0,"), FW.ffi("0,1,0,7,0,0,3,"), FW.ffi("0,1,1,7,0,0,3,"), FW.ffi("0,1,2,7,0,0,3,"), FW.ffi("0,1,3,7,0,0,3,"), FW.ffi("0,1,4,7,0,0,3,"), FW.ffi("0,1,5,7,0,0,3,"), FW.ffi("1,4,9,2,"), FW.ffi("1,4,9,0,")] == ["3,1,2,", "4,2,0,", "2,1,0,3,", "2,1,0,0,", "4,0,0,", "1,0,3,", "1,0,3,", "0,0,3,", "0,0,3,", "0,0,3,", "0,0,3,", "2,9,", "4,9,"] : List<&2, String>} & {[FW.ffi(""), FW.ffi("2,0,"), FW.ffi("0,2,7,0,0,3,"), FW.ffi("0,1,6,7,0,0,3,"), FW.ffi("0,0,7,1,7,6,0,3,"), FW.ffi("1,4,9,"), FW.ffi("1,04,9,2,"), FW.ffi("1,4,9,2,x"), FW.ffi("0,0,7,0,0,3,0,")] == [Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: malformed request"), Wr.err("workflow: input left over"), Wr.err("workflow: input left over")] : List<&2, String>}

law wf_running_within_concurrency:
  for cap: Nat
  for es: List<&2, W.Ev>
  {W.size(W.run(es, W.pool(cap))) == cap : Nat}

law wf_spawned_within_budget:
  for max: Nat
  for n: Nat
  {W.size(W.spawns(n, W.pool(max))) == max : Nat}

law wf_cached_key_spawns_nothing:
  for k: Nat
  for cache: List<&2, Nat>
  for hit: {W.member(k, cache) == True{} : Bool}
  {W.cost(k, cache) == 0n : Nat}

law wf_empty_cache_spawns_all:
  for keys: List<&2, Nat>
  {W.resumed([], keys) == List.length(&2, Nat, keys) : Nat}

law wf_failure_spares_siblings:
  for xs: List<&2, W.Out>
  for ys: List<&2, W.Out>
  {W.results(W.cat(xs, W.Failed{} <> ys)) == W.rcat(W.results(xs), None{} <> W.results(ys)) : List<&2, Maybe<&2, Nat>>}

def wf_step(e: W.Ev, p: W.Pool) -> W.Pool:
  match e:
    case W.Ask{}:
      match p:
        case W.Pool{t, l}:
          match l:
            case 0n:
              W.Pool{t, 0n}
            case 1n+m:
              W.Pool{1n+t, m}
    case W.Settle{}:
      match p:
        case W.Pool{t, l}:
          match t:
            case 0n:
              W.Pool{0n, l}
            case 1n+s:
              W.Pool{s, 1n+l}

law wf_step_exact:
  for e: W.Ev
  for p: W.Pool
  {W.step(e, p) == wf_step(e, p) : W.Pool}

def wf_run(es: List<&2, W.Ev>, p: W.Pool) -> W.Pool:
  match es:
    case Nil{}:
      p
    case e <> rest:
      wf_run(rest, wf_step(e, p))

law wf_run_exact:
  for es: List<&2, W.Ev>
  for p: W.Pool
  {W.run(es, p) == wf_run(es, p) : W.Pool}

def wf_units(p: W.Pool) -> Nat:
  match p:
    case W.Pool{t, l}:
      Nat.add(t, l)

law wf_pool_exact:
  for cap: Nat
  for p: W.Pool
  {W.pool(cap) == W.Pool{0n, cap} : W.Pool} & {W.size(p) == wf_units(p) : Nat}

def wf_min(a: Nat, b: Nat) -> Nat:
  match a b:
    case 0n _:
      0n
    case 1n+x 0n:
      0n
    case 1n+x 1n+y:
      1n+wf_min(x, y)

def wf_spawns(+n: Nat, p: W.Pool) -> W.Pool:
  match p:
    case W.Pool{t, +l}:
      W.Pool{Nat.add(wf_min(n, l), t), Nat.sub(l, n)}

law wf_spawns_exact:
  for n: Nat
  for p: W.Pool
  {W.spawns(n, p) == wf_spawns(n, p) : W.Pool}

def wf_cached(+k: Nat, cache: List<&2, Nat>) -> Bool:
  match cache:
    case Nil{}:
      False{}
    case c <> rest:
      Bool.or(Nat.is_eq(c, k), wf_cached(k, rest))

def wf_cost.of(hit: Bool) -> Nat:
  match hit:
    case True{}:
      0n
    case False{}:
      1n

def wf_cost(+k: Nat, cache: List<&2, Nat>) -> Nat:
  wf_cost.of(wf_cached(k, cache))

def wf_resumed.one(hit: Bool, n: Nat) -> Nat:
  match hit:
    case True{}:
      n
    case False{}:
      1n+n

def wf_resumed(+cache: List<&2, Nat>, keys: List<&2, Nat>) -> Nat:
  match keys:
    case Nil{}:
      0n
    case k <> rest:
      wf_resumed.one(wf_cached(k, cache), wf_resumed(cache, rest))

law wf_resume_exact:
  for +k: Nat
  for +cache: List<&2, Nat>
  for keys: List<&2, Nat>
  {W.member(k, cache) == wf_cached(k, cache) : Bool} & {W.cost(k, cache) == wf_cost(k, cache) : Nat} & {W.resumed(cache, keys) == wf_resumed(cache, keys) : Nat}

type WfCall is Data:
  WfCall{prior: Maybe<&2, W.Sts>, key: Nat}

def wf_record_spawn(a: W.Admit, k: Nat, tail: List<&2, Nat>) -> List<&2, Nat>:
  match a:
    case W.Spawn{}:
      k <> tail
    case _:
      tail

def wf_spawn_keys(+rows: List<&2, W.Row>, calls: List<&2, WfCall>) -> List<&2, Nat>:
  match calls:
    case Nil{}:
      Nil{}
    case WfCall{prior, +k} <> rest:
      wf_record_spawn(A.admit(prior, k, rows), k, wf_spawn_keys(rows, rest))

def wf_fresh_keys(calls: List<&2, WfCall>) -> List<&2, Nat>:
  match calls:
    case Nil{}:
      Nil{}
    case WfCall{Some{s}, k} <> rest:
      wf_fresh_keys(rest)
    case WfCall{None{}, k} <> rest:
      k <> wf_fresh_keys(rest)

def wf_answer_keys(rows: List<&2, W.Row>) -> List<&2, Nat>:
  match rows:
    case Nil{}:
      Nil{}
    case W.Row{k, s} <> rest:
      List.filter.put(Nat, k, wf_answer_keys(rest), wf_answered(s))

def wf_outstanding(+rows: List<&2, W.Row>, keys: List<&2, Nat>) -> List<&2, Nat>:
  match keys:
    case Nil{}:
      Nil{}
    case +k <> rest:
      List.filter.put(Nat, k, wf_outstanding(rows, rest), Bool.not(wf_has(rows, k)))

law wf_replay_safety:
  for +rows: List<&2, W.Row>
  for +calls: List<&2, WfCall>
  {wf_spawn_keys(rows, calls) == wf_outstanding(rows, wf_fresh_keys(calls)) : List<&2, Nat>} &
  {W.resumed(wf_answer_keys(rows), wf_fresh_keys(calls)) == List.length(&2, Nat, wf_outstanding(rows, wf_fresh_keys(calls))) : Nat}

def wf_result(o: W.Out) -> Maybe<&2, Nat>:
  match o:
    case W.Answer{n}:
      Some{n}
    case W.Failed{}:
      None{}

def wf_results(os: List<&2, W.Out>) -> List<&2, Maybe<&2, Nat>>:
  match os:
    case Nil{}:
      Nil{}
    case o <> rest:
      wf_result(o) <> wf_results(rest)

law wf_results_exact:
  for o: W.Out
  for os: List<&2, W.Out>
  {W.result(o) == wf_result(o) : Maybe<&2, Nat>} & {W.results(os) == wf_results(os) : List<&2, Maybe<&2, Nat>>}

law wf_cat_exact:
  for xs: List<&2, W.Out>
  for ys: List<&2, W.Out>
  for rs: List<&2, Maybe<&2, Nat>>
  for ss: List<&2, Maybe<&2, Nat>>
  {W.cat(xs, ys) == List.append(&2, W.Out, xs, ys) : List<&2, W.Out>} & {W.rcat(rs, ss) == List.append(&2, Maybe<&2, Nat>, rs, ss) : List<&2, Maybe<&2, Nat>>}
